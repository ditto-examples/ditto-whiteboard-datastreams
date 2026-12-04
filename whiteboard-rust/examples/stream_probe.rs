//! SDK-backed protocol probe. Run two processes with separate instance directories.
//! Both sides send valid Hello and live frames on the real whiteboard topics.
use anyhow::{ensure, Result};
use std::{
    thread,
    time::{Duration, Instant},
};
use whiteboard_core::*;
use whiteboard_transport::{
    config::Config,
    persistence::Instance,
    recovery::{Action, Recovery},
    sdk::Driver,
    Event, Lane, Transport,
};
fn main() -> Result<()> {
    let config = Config::load()?;
    let instance = Instance::open(&config.data_dir)?;
    let credentials = config
        .credentials
        .ok_or_else(|| anyhow::anyhow!("Probe needs DITTO_DATABASE_ID and DITTO_LICENSE"))?;
    let mut driver = Driver::new(credentials, config.data_dir.join("sdk"))?;
    let peer = driver.peer_key().to_owned();
    let (seq, lam) = instance.clocks(&peer);
    let mut session = Session::new(Clock::new(
        peer.clone(),
        seq,
        lam,
        instance.reservations(&peer),
    )?);
    let profile = instance.profile(&peer);
    let mut recovery = Recovery::new(profile.clone());
    session.local(|id, stamp| Operation::Profile { id, stamp, profile })?;
    driver.set_active(true)?;
    println!("Probe peer {peer}; waiting up to 60 seconds for bidirectional reliable/live frames");
    let live_session = uuid::Uuid::new_v4().to_string();
    let start = Instant::now();
    let mut received_state = 0;
    let mut received_live = 0;
    let mut sent = 0;
    let mut last_send = 0;
    while start.elapsed() < Duration::from_secs(60) {
        let now = start.elapsed().as_millis() as u64;
        let mut actions = Vec::new();
        while let Some(event) = driver.poll() {
            match event {
                Event::Connected(p) => actions.extend(recovery.connected(&p, &session, now)),
                Event::Disconnected(p) => recovery.disconnected(&p),
                Event::Reliable(p, b) => {
                    let e = protocol::decode_envelope(&b, &p)?;
                    if matches!(e.payload, Some(wire::envelope::Payload::Hello(_))) {
                        received_state += 1;
                    }
                    actions.extend(recovery.receive(&p, &b, &mut session, now)?);
                }
                Event::Live(p, b) => {
                    protocol::decode_live(&b, &p, now)?;
                    received_live += 1;
                }
                Event::Diagnostic(s) => println!("Transport: {s}"),
            }
        }
        actions.extend(recovery.tick(&mut session, now));
        for action in actions {
            match action {
                Action::Send { peer, bytes } => driver.send(&peer, Lane::Reliable, bytes)?,
                Action::Reconnect { peer, .. } => driver.reconnect(&peer),
            }
        }
        if now - last_send >= 100 {
            last_send = now;
            sent += 1;
            let preview = Preview {
                peer: peer.clone(),
                session: live_session.clone(),
                sequence: sent,
                gesture: "probe-gesture".into(),
                tool: Tool::Pen,
                color: PALETTE[1],
                points: vec![Point::new(20, 20), Point::new(40, 40)],
                expires: now + 2000,
            };
            let bytes = protocol::encode_live(&preview)?;
            for (p, _) in recovery.people() {
                driver.send(&p, Lane::Live, bytes.clone())?;
            }
        }
        if received_state >= 3 && received_live >= 3 {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    driver.shutdown();
    ensure!(
        received_state >= 3 && received_live >= 3,
        "Probe timed out: {received_state} reliable Hello / {received_live} live frames received"
    );
    println!("Received and validated {received_state} reliable Hello and {received_live} unreliable preview frames. Run on both sides; this does not certify board convergence.");
    Ok(())
}
