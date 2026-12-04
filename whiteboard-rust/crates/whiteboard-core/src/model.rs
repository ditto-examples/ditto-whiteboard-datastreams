use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use std::{cmp::Ordering, collections::BTreeMap};

pub const WIDTH: i32 = 3840;
pub const HEIGHT: i32 = 2160;
pub const MAX_COUNTER: u64 = 1 << 60;
pub const MAX_LAMPORT: u64 = MAX_COUNTER - 10_001;
pub const PALETTE: [i32; 8] = [
    0xff1d1b20u32 as i32,
    0xff0057b8u32 as i32,
    0xff007a3du32 as i32,
    0xffc62828u32 as i32,
    0xff7b1fa2u32 as i32,
    0xffa94700u32 as i32,
    0xff00838fu32 as i32,
    0xffad1457u32 as i32,
];
pub fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}
/// Compares strings lexicographically by UTF-16 code units for protocol compatibility.
pub fn utf16_cmp(a: &str, b: &str) -> Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}
pub fn valid_key(s: &str) -> bool {
    !s.trim().is_empty() && utf16_len(s) <= 512
}
pub fn valid_gesture(s: &str) -> bool {
    !s.trim().is_empty() && utf16_len(s) <= 640
}
pub fn valid_text(s: &str, max: usize) -> bool {
    (1..=max).contains(&utf16_len(s))
        && !s
            .chars()
            .any(|c| (c as u32) <= 31 || (127..=159).contains(&(c as u32)))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}
impl Point {
    pub fn new(x: i32, y: i32) -> Self {
        Self { x, y }
    }
    pub fn clamped(self) -> Self {
        Self::new(self.x.clamp(0, WIDTH), self.y.clamp(0, HEIGHT))
    }
    pub fn valid(self) -> bool {
        (0..=WIDTH).contains(&self.x) && (0..=HEIGHT).contains(&self.y)
    }
}
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OperationId {
    pub sender_peer_key: String,
    pub sender_sequence: u64,
}
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ObjectId {
    pub origin: OperationId,
    #[serde(default)]
    pub fragment_digest: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Stamp {
    pub lamport: u64,
    pub peer_key: String,
    pub sender_sequence: u64,
}
impl Ord for Stamp {
    fn cmp(&self, other: &Self) -> Ordering {
        self.lamport
            .cmp(&other.lamport)
            .then_with(|| utf16_cmp(&self.peer_key, &other.peer_key))
            .then(self.sender_sequence.cmp(&other.sender_sequence))
    }
}
impl PartialOrd for Stamp {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    pub peer_key: String,
    pub display_name: String,
    pub color_argb: i32,
}
impl Profile {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            valid_key(&self.peer_key)
                && valid_text(&self.display_name, 24)
                && PALETTE.contains(&self.color_argb),
            "Invalid profile name, owner, or color"
        );
        Ok(())
    }
}
fn stroke_width() -> i32 {
    10
}
fn text_size() -> i32 {
    48
}
fn eraser_radius() -> i32 {
    40
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TextFont {
    #[default]
    System,
    Rounded,
    Serif,
    Monospaced,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Object {
    Freehand {
        id: ObjectId,
        stamp: Stamp,
        #[serde(rename = "colorArgb")]
        color_argb: i32,
        #[serde(default = "stroke_width")]
        width: i32,
        points: Vec<Point>,
    },
    Line {
        id: ObjectId,
        stamp: Stamp,
        #[serde(rename = "colorArgb")]
        color_argb: i32,
        #[serde(default = "stroke_width")]
        width: i32,
        start: Point,
        end: Point,
    },
    Rectangle {
        id: ObjectId,
        stamp: Stamp,
        #[serde(rename = "colorArgb")]
        color_argb: i32,
        #[serde(default = "stroke_width")]
        width: i32,
        start: Point,
        end: Point,
    },
    Ellipse {
        id: ObjectId,
        stamp: Stamp,
        #[serde(rename = "colorArgb")]
        color_argb: i32,
        #[serde(default = "stroke_width")]
        width: i32,
        start: Point,
        end: Point,
    },
    Text {
        id: ObjectId,
        stamp: Stamp,
        #[serde(rename = "colorArgb")]
        color_argb: i32,
        anchor: Point,
        text: String,
        #[serde(default = "text_size")]
        size: i32,
        #[serde(default)]
        font: TextFont,
    },
}
impl Object {
    pub fn id(&self) -> &ObjectId {
        match self {
            Self::Freehand { id, .. }
            | Self::Line { id, .. }
            | Self::Rectangle { id, .. }
            | Self::Ellipse { id, .. }
            | Self::Text { id, .. } => id,
        }
    }
    pub fn stamp(&self) -> &Stamp {
        match self {
            Self::Freehand { stamp, .. }
            | Self::Line { stamp, .. }
            | Self::Rectangle { stamp, .. }
            | Self::Ellipse { stamp, .. }
            | Self::Text { stamp, .. } => stamp,
        }
    }
    pub fn color(&self) -> i32 {
        match self {
            Self::Freehand { color_argb, .. }
            | Self::Line { color_argb, .. }
            | Self::Rectangle { color_argb, .. }
            | Self::Ellipse { color_argb, .. }
            | Self::Text { color_argb, .. } => *color_argb,
        }
    }
    pub fn width(&self) -> i32 {
        match self {
            Self::Freehand { width, .. }
            | Self::Line { width, .. }
            | Self::Rectangle { width, .. }
            | Self::Ellipse { width, .. } => *width,
            Self::Text { .. } => 0,
        }
    }
    pub fn validate(&self) -> Result<()> {
        ensure!(PALETTE.contains(&self.color()), "Unapproved color");
        match self {
            Self::Freehand { width, points, .. } => ensure!(
                (1..=256).contains(width)
                    && (1..=128).contains(&points.len())
                    && points.iter().all(|p| p.valid()),
                "Invalid stroke"
            ),
            Self::Line {
                width, start, end, ..
            }
            | Self::Rectangle {
                width, start, end, ..
            }
            | Self::Ellipse {
                width, start, end, ..
            } => {
                ensure!(
                    (1..=256).contains(width) && start.valid() && end.valid(),
                    "Invalid shape"
                );
                if !matches!(self, Self::Line { .. }) {
                    ensure!(
                        start.x != end.x && start.y != end.y,
                        "Shape needs visible area"
                    );
                }
            }
            Self::Text {
                anchor, text, size, ..
            } => ensure!(
                anchor.valid() && valid_text(text, 200) && (1..=256).contains(size),
                "Invalid text"
            ),
        }
        Ok(())
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Operation {
    Commit {
        id: OperationId,
        stamp: Stamp,
        #[serde(rename = "boardObject")]
        board_object: Object,
        #[serde(default, rename = "gestureId")]
        gesture_id: String,
    },
    Erase {
        id: OperationId,
        stamp: Stamp,
        path: Vec<Point>,
        #[serde(default = "eraser_radius")]
        radius: i32,
        #[serde(default, rename = "gestureId")]
        gesture_id: String,
    },
    Clear {
        id: OperationId,
        stamp: Stamp,
    },
    Profile {
        id: OperationId,
        stamp: Stamp,
        profile: Profile,
    },
}
impl Operation {
    pub fn id(&self) -> &OperationId {
        match self {
            Self::Commit { id, .. }
            | Self::Erase { id, .. }
            | Self::Clear { id, .. }
            | Self::Profile { id, .. } => id,
        }
    }
    pub fn stamp(&self) -> &Stamp {
        match self {
            Self::Commit { stamp, .. }
            | Self::Erase { stamp, .. }
            | Self::Clear { stamp, .. }
            | Self::Profile { stamp, .. } => stamp,
        }
    }
    pub fn gesture(&self) -> Option<&str> {
        match self {
            Self::Commit { gesture_id, .. } | Self::Erase { gesture_id, .. } => Some(gesture_id),
            _ => None,
        }
    }
    pub fn canonical(&self) -> Vec<u8> {
        serde_json::to_vec(self).expect("typed operation serializes")
    }
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        ensure!(bytes.len() <= 512 * 1024, "Operation JSON too large");
        let mut op: Self = serde_json::from_slice(bytes)?;
        // Kotlin defaults depend on id. Only absent fields receive that default.
        let value: serde_json::Value = serde_json::from_slice(bytes)?;
        if value.get("gestureId").is_none() {
            let default = format!("{}:{}", op.id().sender_peer_key, op.id().sender_sequence);
            match &mut op {
                Self::Commit { gesture_id, .. } | Self::Erase { gesture_id, .. } => {
                    *gesture_id = default
                }
                _ => {}
            }
        }
        Ok(op)
    }
    pub fn validate(&self, sender: Option<&str>) -> Result<()> {
        let id = self.id();
        let s = self.stamp();
        ensure!(
            valid_key(&id.sender_peer_key)
                && (1..=MAX_COUNTER).contains(&id.sender_sequence)
                && (1..=MAX_COUNTER).contains(&s.lamport),
            "Invalid operation identity/counter"
        );
        ensure!(
            s.peer_key == id.sender_peer_key
                && s.sender_sequence == id.sender_sequence
                && sender.is_none_or(|p| p == id.sender_peer_key),
            "Operation sender/stamp mismatch"
        );
        if let Some(g) = self.gesture() {
            ensure!(valid_gesture(g), "Invalid gesture id");
        }
        match self {
            Self::Commit {
                board_object: o, ..
            } => {
                ensure!(
                    o.id().origin == *id && o.id().fragment_digest.is_empty() && o.stamp() == s,
                    "Object identity mismatch"
                );
                o.validate()?;
            }
            Self::Erase { path, radius, .. } => ensure!(
                (1..=32).contains(&path.len())
                    && path.iter().all(|p| p.valid())
                    && (1..=512).contains(radius),
                "Invalid eraser"
            ),
            Self::Profile { profile, .. } => {
                profile.validate()?;
                ensure!(
                    profile.peer_key == id.sender_peer_key,
                    "Profile owner mismatch"
                );
            }
            Self::Clear { .. } => {}
        }
        Ok(())
    }
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Board {
    pub objects: Vec<Object>,
    pub profiles: BTreeMap<String, Profile>,
    pub clear_watermark: Option<Stamp>,
}
impl Board {
    pub fn rebuild<'a>(ops: impl Iterator<Item = &'a Operation>) -> Self {
        let mut ops: Vec<_> = ops.collect();
        ops.sort_by(|a, b| a.stamp().cmp(b.stamp()));
        let mut board = Self::default();
        for op in ops {
            match op {
                Operation::Clear { stamp, .. } => {
                    board.objects.clear();
                    board.clear_watermark = Some(stamp.clone());
                }
                Operation::Profile { profile, .. } => {
                    board
                        .profiles
                        .insert(profile.peer_key.clone(), profile.clone());
                }
                Operation::Commit { board_object, .. } => {
                    if board.objects.len() < 512 {
                        board.objects.push(board_object.clone());
                    }
                }
                Operation::Erase {
                    id, path, radius, ..
                } => {
                    board.objects = crate::geometry::erase(&board.objects, id, path, *radius);
                }
            }
        }
        board
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tool {
    #[default]
    Pen,
    Line,
    Rectangle,
    Ellipse,
    Text,
    Eraser,
    Hand,
}
impl Tool {
    pub fn from_wire(n: u32) -> Result<Self> {
        Ok(match n {
            0 => Self::Pen,
            1 => Self::Line,
            2 => Self::Rectangle,
            3 => Self::Ellipse,
            4 => Self::Text,
            5 => Self::Eraser,
            _ => anyhow::bail!("Invalid live tool"),
        })
    }
}
#[derive(Clone, Debug)]
pub struct Preview {
    pub peer: String,
    pub session: String,
    pub sequence: u64,
    pub gesture: String,
    pub tool: Tool,
    pub color: i32,
    pub points: Vec<Point>,
    pub expires: u64,
}
