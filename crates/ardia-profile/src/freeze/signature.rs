use super::{Frame, Image, Images, Stack, build_of, fnv1a};

const SIGNATURE_FRAMES: usize = 3;
const SIGNATURE_LEAF_FRAMES: usize = 8;

fn frame_key(images: &Images, frame: &Frame) -> String {
    format!(
        "{}@{}+{:x}",
        frame.image.name(),
        build_of(images, frame.image),
        frame.offset
    )
}

fn system_leaf(frames: &[Frame]) -> Option<&[Frame]> {
    let leaf = frames.get(..SIGNATURE_LEAF_FRAMES)?;
    let in_system = leaf.iter().any(|frame| frame.image == Image::System);
    let in_own = leaf.iter().any(|frame| frame.image.is_own());
    (in_system && !in_own).then_some(leaf)
}

pub fn signature(thread: &str, stack: &Stack, images: &Images) -> String {
    let frames = stack.frames();
    let keyed: Vec<String> = match system_leaf(frames) {
        Some(leaf) => leaf.iter().map(|frame| frame_key(images, frame)).collect(),
        None => frames
            .iter()
            .filter(|frame| frame.image.is_own())
            .take(SIGNATURE_FRAMES)
            .map(|frame| frame_key(images, frame))
            .collect(),
    };
    if keyed.is_empty() {
        format!("none_{thread}")
    } else {
        format!(
            "sig_{:08x}",
            fnv1a(&format!("{thread}|{}", keyed.join("|")))
        )
    }
}

pub fn top_signature(thread: &str, stack: &Stack, images: &Images) -> String {
    let top: Vec<String> = stack
        .frames()
        .iter()
        .take(SIGNATURE_FRAMES)
        .map(|frame| frame_key(images, frame))
        .collect();
    format!("top_{:08x}", fnv1a(&format!("{thread}|{}", top.join("|"))))
}
