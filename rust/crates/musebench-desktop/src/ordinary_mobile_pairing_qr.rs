//! A local byte-mode QR encoder for the fixed-size v1 Android invitation.
//! Version 14, error correction M, 365 data bytes and 216 parity bytes.
//! Neither the payload nor the rendered image leaves the settings pane.
use gpui_kit::RenderImage;
use std::sync::Arc;
use zeroize::Zeroizing;

const SIDE: usize = 73;
const DATA: usize = 365;
const ECC: usize = 24;
const BLOCKS: usize = 9;
type Matrix = [[bool; SIDE]; SIDE];

fn multiply(mut a: u8, mut b: u8) -> u8 {
    let mut value = 0;
    while b != 0 {
        if b & 1 != 0 { value ^= a; }
        a = (a << 1) ^ if a & 0x80 != 0 { 0x1d } else { 0 };
        b >>= 1;
    }
    value
}

fn codewords(link: &str) -> Option<Zeroizing<Vec<u8>>> {
    if !link.starts_with("musebench://pair?data=") || link.len() > DATA - 3 || !link.is_ascii() {
        return None;
    }
    // 4-bit byte-mode indicator, 16-bit length, data and 4-bit terminator.
    let mut data = Zeroizing::new(Vec::with_capacity(DATA));
    data.push(0x40 | (link.len() >> 12) as u8);
    data.push((link.len() >> 4) as u8);
    let mut carry = (link.len() as u8) << 4;
    for byte in link.bytes() {
        data.push(carry | (byte >> 4));
        carry = byte << 4;
    }
    data.push(carry);
    let mut pad = 0xec;
    while data.len() < DATA { data.push(pad); pad ^= 0xfd; }

    // Reed–Solomon generator with roots alpha^0 .. alpha^23 in GF(256).
    let mut generator = [0u8; ECC + 1];
    generator[0] = 1;
    let mut root = 1;
    for degree in 0..ECC {
        for i in (1..=degree + 1).rev() {
            let term = multiply(root, generator[i - 1]);
            generator[i] ^= term;
        }
        root = multiply(root, 2);
    }
    let mut parity = Zeroizing::new([0u8; BLOCKS * ECC]);
    let mut blocks = Vec::new();
    let mut at = 0;
    for i in 0..BLOCKS {
        // Four short blocks of 40 bytes and five long blocks of 41.
        let end = at + if i < 4 { 40 } else { 41 };
        let block = &data[at..end];
        let check = &mut parity[i * ECC..(i + 1) * ECC];
        for &byte in block {
            let factor = byte ^ check[0];
            check.copy_within(1.., 0);
            check[ECC - 1] = 0;
            for j in 0..ECC { check[j] ^= multiply(generator[j + 1], factor); }
        }
        blocks.push(block);
        at = end;
    }
    let mut out = Zeroizing::new(Vec::with_capacity(DATA + ECC * BLOCKS));
    for column in 0..41 {
        for block in &blocks {
            if let Some(&byte) = block.get(column) { out.push(byte); }
        }
    }
    for column in 0..ECC {
        for i in 0..BLOCKS { out.push(parity[i * ECC + column]); }
    }
    Some(out)
}

fn layout() -> (Matrix, Matrix) {
    let mut pixels = [[false; SIDE]; SIDE];
    let mut reserved = pixels;
    let mut set = |x: usize, y: usize, black: bool| {
        pixels[y][x] = black;
        reserved[y][x] = true;
    };
    for i in 0..SIDE {
        set(6, i, i % 2 == 0);
        set(i, 6, i % 2 == 0);
    }
    for (cx, cy) in [(3usize, 3usize), (SIDE - 4, 3), (3, SIDE - 4)] {
        for y in cy.saturating_sub(4)..=(cy + 4).min(SIDE - 1) {
            for x in cx.saturating_sub(4)..=(cx + 4).min(SIDE - 1) {
                let radius = x.abs_diff(cx).max(y.abs_diff(cy));
                set(x, y, radius <= 1 || radius == 3);
            }
        }
    }
    for cy in [6usize, 26, 46, 66] {
        for cx in [6usize, 26, 46, 66] {
            if matches!((cx, cy), (6, 6) | (6, 66) | (66, 6)) { continue; }
            for y in cy - 2..=cy + 2 {
                for x in cx - 2..=cx + 2 {
                    set(x, y, x.abs_diff(cx).max(y.abs_diff(cy)) != 1);
                }
            }
        }
    }
    // Version 14 BCH value and the two copies of the format field.
    let mut version = 14u32;
    for _ in 0..12 { version = (version << 1) ^ ((version >> 11) * 0x1f25); }
    version |= 14 << 12;
    for i in 0..18 {
        let x = SIDE - 11 + i % 3;
        let y = i / 3;
        let bit = (version >> i) & 1 != 0;
        set(x, y, bit);
        set(y, x, bit);
    }
    // M, data mask 0, BCH encoded and XORed with the QR format mask.
    for i in 0..15 {
        let bit = (0x5412 >> i) & 1 != 0;
        match i {
            0..=5 => set(8, i, bit),
            6 => set(8, 7, bit),
            7 => set(8, 8, bit),
            8 => set(7, 8, bit),
            _ => set(14 - i, 8, bit),
        }
        if i < 8 { set(SIDE - 1 - i, 8, bit); } else { set(8, SIDE - 15 + i, bit); }
    }
    set(8, SIDE - 8, true);
    (pixels, reserved)
}

pub(super) fn render(link: &str) -> Option<Arc<RenderImage>> {
    let words = codewords(link)?;
    let (mut pixels, reserved) = layout();
    let mut right = SIDE - 1;
    let mut up = true;
    let mut at = 0;
    while right > 0 {
        if right == 6 { right -= 1; }
        for i in 0..SIDE {
            let y = if up { SIDE - 1 - i } else { i };
            for x in [right, right - 1] {
                if reserved[y][x] { continue; }
                let bit = words.get(at / 8).is_some_and(|byte| *byte & (0x80u8 >> (at % 8)) != 0);
                pixels[y][x] = bit ^ ((x + y) % 2 == 0);
                at += 1;
            }
        }
        up = !up;
        right = right.saturating_sub(2);
    }
    if at != words.len() * 8 + 3 { return None; }
    // Four blank modules on each side and integer module scaling.
    let edge = ((SIDE + 8) * 6) as u32;
    let bitmap = image::RgbaImage::from_fn(edge, edge, |x, y| {
        let x = x as usize / 6;
        let y = y as usize / 6;
        let inside = (4..SIDE + 4).contains(&x) && (4..SIDE + 4).contains(&y);
        let v = if inside && pixels[y - 4][x - 4] { 0 } else { 255 };
        image::Rgba([v, v, v, 255])
    });
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(bitmap)])))
}
