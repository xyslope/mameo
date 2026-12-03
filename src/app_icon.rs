pub const SIZE: u32 = 32;
pub const RGBA: &[u8; (SIZE * SIZE * 4) as usize] =
    include_bytes!(concat!(env!("OUT_DIR"), "/mameo-icon.rgba"));
