use crate::{
    config::Config,
    persistence::Instance,
    recovery::{Action, Recovery},
};
use anyhow::{ensure, Result};
use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};
use whiteboard_core::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lane {
    Reliable,
    Live,
}
#[derive(Debug)]
pub enum Event {
    Connected(String),
    Disconnected(String),
    Reliable(String, Vec<u8>),
    Live(String, Vec<u8>),
    Diagnostic(String),
}
/// Application abstraction. Implementations enqueue promptly; no SDK waits occur in UI/session code.
pub trait Transport: Send {
    fn peer_key(&self) -> &str;
    fn set_active(&mut self, active: bool) -> Result<()>;
    fn send(&mut self, peer: &str, lane: Lane, bytes: Vec<u8>) -> Result<()>;
    fn poll(&mut self) -> Option<Event>;
    fn reconnect(&mut self, peer: &str);
    fn shutdown(&mut self);
}
pub struct LocalTransport {
    peer: String,
}
impl LocalTransport {
    pub fn new(peer: String) -> Self {
        Self { peer }
    }
}
impl Transport for LocalTransport {
    fn peer_key(&self) -> &str {
        &self.peer
    }
    fn set_active(&mut self, _: bool) -> Result<()> {
        Ok(())
    }
    fn send(&mut self, _: &str, _: Lane, _: Vec<u8>) -> Result<()> {
        Ok(())
    }
    fn poll(&mut self) -> Option<Event> {
        None
    }
    fn reconnect(&mut self, _: &str) {}
    fn shutdown(&mut self) {}
}

/// Used for unreliable lanes: drop oldest rather than waiting in an SDK callback.
pub struct DropOldest<T> {
    queue: Mutex<VecDeque<T>>,
    capacity: usize,
}
impl<T> DropOldest<T> {
    pub fn new(capacity: usize) -> Self {
        assert!(capacity > 0);
        Self {
            queue: Mutex::new(VecDeque::new()),
            capacity,
        }
    }
    pub fn push(&self, value: T) {
        let mut q = self.queue.lock().unwrap();
        if q.len() == self.capacity {
            q.pop_front();
        }
        q.push_back(value);
    }
    pub fn pop(&self) -> Option<T> {
        self.queue.lock().unwrap().pop_front()
    }
}
#[derive(Clone, Debug)]
pub struct Gesture {
    pub tool: Tool,
    pub points: Vec<Point>,
    pub color: i32,
    pub text: String,
    pub size: i32,
    pub font: TextFont,
    pub id: String,
}
impl Gesture {
    pub fn operation(&self, id: OperationId, stamp: Stamp) -> Result<Operation> {
        ensure!(!self.points.is_empty(), "Gesture is empty");
        let points = geometry::sample(
            &geometry::simplify(&self.points, 2.),
            if self.tool == Tool::Eraser { 32 } else { 128 },
        );
        let start = points[0];
        let end = *points.last().unwrap();
        if self.tool == Tool::Eraser {
            return Ok(Operation::Erase {
                id,
                stamp,
                path: points,
                radius: 40,
                gesture_id: self.id.clone(),
            });
        }
        let oid = ObjectId {
            origin: id.clone(),
            fragment_digest: String::new(),
        };
        let board_object = match self.tool {
            Tool::Pen => Object::Freehand {
                id: oid,
                stamp: stamp.clone(),
                color_argb: self.color,
                width: 10,
                points,
            },
            Tool::Line => Object::Line {
                id: oid,
                stamp: stamp.clone(),
                color_argb: self.color,
                width: 10,
                start,
                end,
            },
            Tool::Rectangle => Object::Rectangle {
                id: oid,
                stamp: stamp.clone(),
                color_argb: self.color,
                width: 10,
                start,
                end,
            },
            Tool::Ellipse => Object::Ellipse {
                id: oid,
                stamp: stamp.clone(),
                color_argb: self.color,
                width: 10,
                start,
                end,
            },
            Tool::Text => Object::Text {
                id: oid,
                stamp: stamp.clone(),
                color_argb: self.color,
                anchor: start,
                text: self.text.clone(),
                size: self.size,
                font: self.font,
            },
            Tool::Eraser | Tool::Hand => anyhow::bail!("Navigation is local"),
        };
        Ok(Operation::Commit {
            id,
            stamp,
            board_object,
            gesture_id: self.id.clone(),
        })
    }
}
pub enum Command {
    Commit(Gesture),
    Clear,
    Profile { display_name: String, color: i32 },
    Pause(bool),
}
#[derive(Clone, Default)]
pub struct View {
    pub board: Board,
    pub previews: Vec<Preview>,
    pub profile: Option<Profile>,
    pub people: Vec<(Profile, bool)>,
    pub status: String,
    pub diagnostics: Vec<String>,
    pub operations: usize,
    pub digest: String,
    pub paused: bool,
    pub ready: bool,
}
pub struct AppHandle {
    commands: SyncSender<Command>,
    pub live: Arc<DropOldest<Gesture>>,
    view: Arc<Mutex<Arc<View>>>,
    stop: Arc<AtomicBool>,
    join: Option<thread::JoinHandle<()>>,
}
impl AppHandle {
    pub fn start(config: Config) -> Result<Self> {
        let instance = Instance::open(&config.data_dir)?;
        let (tx, rx) = mpsc::sync_channel(64);
        let live = Arc::new(DropOldest::new(2));
        let view = Arc::new(Mutex::new(Arc::new(View {
            status: "Starting whiteboard…".into(),
            ..View::default()
        })));
        let stop = Arc::new(AtomicBool::new(false));
        let (v, l, st) = (view.clone(), live.clone(), stop.clone());
        let join=thread::Builder::new().name("whiteboard-session".into()).spawn(move||{
            let result=(||->Result<()>{
                let collaboration=config.credentials.is_some();
                let transport:Box<dyn Transport>=if let Some(credentials)=config.credentials{
                    #[cfg(feature="ditto")] {Box::new(crate::sdk::Driver::new(credentials,config.data_dir.join("sdk"))?)}
                    #[cfg(not(feature="ditto"))] {let _=credentials;anyhow::bail!("Credentials supplied. Build with --features ditto once SDK 5.4 is available, or unset credentials for local preview");}
                }else{Box::new(LocalTransport::new(instance.preview_key()))};
                run(transport,instance,rx,l,v.clone(),st,collaboration)
            })();
            if let Err(e)=result{let mut current=(**v.lock().unwrap()).clone();current.status=e.to_string();current.ready=false;*v.lock().unwrap()=Arc::new(current);}
        })?;
        Ok(Self {
            commands: tx,
            live,
            view,
            stop,
            join: Some(join),
        })
    }
    pub fn submit(&self, c: Command) -> Result<()> {
        self.commands
            .try_send(c)
            .map_err(|_| anyhow::anyhow!("Session is busy or stopped; please try again"))
    }
    pub fn view(&self) -> Arc<View> {
        self.view.lock().unwrap().clone()
    }
}
impl Drop for AppHandle {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}
fn run(
    mut transport: Box<dyn Transport>,
    instance: Instance,
    commands: Receiver<Command>,
    live: Arc<DropOldest<Gesture>>,
    view: Arc<Mutex<Arc<View>>>,
    stop: Arc<AtomicBool>,
    collaboration: bool,
) -> Result<()> {
    let peer = transport.peer_key().to_owned();
    let (seq, lam) = instance.clocks(&peer);
    let mut s = Session::new(Clock::new(
        peer.clone(),
        seq,
        lam,
        instance.reservations(&peer),
    )?);
    let profile = instance.profile(&peer);
    profile.validate()?;
    s.local(|id, stamp| Operation::Profile {
        id,
        stamp,
        profile: profile.clone(),
    })?;
    let mut recovery = Recovery::new(profile);
    transport.set_active(true)?;
    let start = Instant::now();
    let mut paused = false;
    let mut diagnostics = VecDeque::new();
    let mut live_sequence = 0;
    let live_session = uuid::Uuid::new_v4().to_string();
    let mut last_live = 0;
    let mut last_view = 0;
    while !stop.load(Ordering::Acquire) {
        let now = start.elapsed().as_millis() as u64;
        let mut actions = Vec::new();
        for _ in 0..128 {
            let Some(event) = transport.poll() else { break };
            match event {
                Event::Connected(p) => {
                    if !paused {
                        actions.extend(recovery.connected(&p, &s, now));
                    }
                }
                Event::Disconnected(p) => {
                    recovery.disconnected(&p);
                    s.forget_peer(&p);
                }
                Event::Reliable(p, b) => {
                    if !paused {
                        match recovery.receive(&p, &b, &mut s, now) {
                            Ok(a) => actions.extend(a),
                            Err(e) => {
                                diagnostic(&mut diagnostics, e.to_string());
                                transport.reconnect(&p);
                                recovery.disconnected(&p);
                                s.forget_peer(&p);
                            }
                        }
                    }
                }
                Event::Live(p, b) => {
                    if !paused && !recovery.hydrating(&p) {
                        if let Ok(p) = protocol::decode_live(&b, &p, now) {
                            s.preview(p);
                        }
                    }
                }
                Event::Diagnostic(message) => diagnostic(&mut diagnostics, message),
            }
        }
        for _ in 0..64 {
            let Ok(command) = commands.try_recv() else {
                break;
            };
            let result = (|| -> Result<()> {
                match command {
                    Command::Pause(value) => {
                        paused = value;
                        transport.set_active(!paused)?;
                        recovery.pause();
                        s.previews.clear();
                    }
                    Command::Clear => {
                        let op = s.local(|id, stamp| Operation::Clear { id, stamp })?;
                        broadcast_operation(&recovery, &mut actions, &op)?;
                    }
                    Command::Commit(g) => {
                        let (id, stamp) = s.clock.next_stamp()?;
                        let op = g.operation(id, stamp)?;
                        s.apply(std::slice::from_ref(&op))?;
                        broadcast_operation(&recovery, &mut actions, &op)?;
                    }
                    Command::Profile {
                        display_name,
                        color,
                    } => {
                        let profile = Profile {
                            peer_key: peer.clone(),
                            display_name,
                            color_argb: color,
                        };
                        profile.validate()?;
                        instance.save_profile(profile.clone())?;
                        let op = s.local(|id, stamp| Operation::Profile {
                            id,
                            stamp,
                            profile: profile.clone(),
                        })?;
                        recovery.profile = profile;
                        broadcast_operation(&recovery, &mut actions, &op)?;
                    }
                }
                Ok(())
            })();
            if let Err(e) = result {
                diagnostic(&mut diagnostics, e.to_string());
            }
        }
        if !paused {
            actions.extend(recovery.tick(&mut s, now));
            if now.saturating_sub(last_live) >= 33 {
                if let Some(g) = live.pop() {
                    last_live = now;
                    live_sequence += 1;
                    let preview = Preview {
                        peer: peer.clone(),
                        session: live_session.clone(),
                        sequence: live_sequence,
                        gesture: g.id,
                        tool: g.tool,
                        color: g.color,
                        points: geometry::sample(&g.points, 64),
                        expires: now + 2000,
                    };
                    if let Ok(bytes) = protocol::encode_live(&preview) {
                        for (p, _) in recovery.people() {
                            let _ = transport.send(&p, Lane::Live, bytes.clone());
                        }
                    }
                }
            }
        }
        for action in actions {
            match action {
                Action::Send { peer, bytes } => {
                    if let Err(e) = transport.send(&peer, Lane::Reliable, bytes) {
                        diagnostic(&mut diagnostics, e.to_string());
                        transport.reconnect(&peer);
                        recovery.disconnected(&peer);
                    }
                }
                Action::Reconnect { peer, reason } => {
                    diagnostic(&mut diagnostics, reason);
                    transport.reconnect(&peer);
                    recovery.disconnected(&peer);
                    s.forget_peer(&peer);
                }
            }
        }
        s.expire(now);
        if now.saturating_sub(last_view) >= 16 {
            last_view = now;
            let people = recovery
                .people()
                .into_iter()
                .map(|(key, ready)| {
                    let profile = s.profiles.get(&key).cloned().unwrap_or(Profile {
                        peer_key: key,
                        display_name: "Connecting…".into(),
                        color_argb: PALETTE[0],
                    });
                    (profile, ready)
                })
                .collect();
            let next = View {
                board: s.board.clone(),
                previews: s.previews.values().cloned().collect(),
                profile: Some(recovery.profile.clone()),
                people,
                status: if !collaboration {
                    "Local preview · nearby collaboration is off".into()
                } else if paused {
                    "Nearby collaboration paused".into()
                } else {
                    "LAN collaboration · reconciling peers by digest".into()
                },
                diagnostics: diagnostics.iter().cloned().collect(),
                operations: s.log.operations.len(),
                digest: s.log.digest().iter().map(|b| format!("{b:02x}")).collect(),
                paused,
                ready: true,
            };
            *view.lock().unwrap() = Arc::new(next);
        }
        thread::sleep(Duration::from_millis(8));
    }
    recovery.pause();
    transport.shutdown();
    Ok(())
}
fn broadcast_operation(
    recovery: &Recovery,
    actions: &mut Vec<Action>,
    op: &Operation,
) -> Result<()> {
    let bytes = protocol::encode_operation(op)?;
    for (peer, _) in recovery.people() {
        actions.push(Action::Send {
            peer,
            bytes: bytes.clone(),
        });
    }
    Ok(())
}
fn diagnostic(messages: &mut VecDeque<String>, s: String) {
    messages.push_back(s.chars().take(240).collect());
    while messages.len() > 32 {
        messages.pop_front();
    }
}
