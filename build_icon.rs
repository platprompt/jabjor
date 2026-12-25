//! Shared build script: gives each program its icon, drawn by the same code as the tray icon.
fn main() {
    println!("cargo:rerun-if-changed=../../build_icon.rs");
    let sizes = [16i32, 24, 32, 48, 256];
    let mut head = vec![0u8, 0, 1, 0, sizes.len() as u8, 0];
    let mut body = vec![];
    for n in sizes {
        let px = jab_core::win::icon_pixels(n, true);
        let mask = vec![0u8; (((n + 31) / 32 * 4) * n) as usize];
        let len = 40 + px.len() + mask.len();
        head.extend([(n & 255) as u8, (n & 255) as u8, 0, 0, 1, 0, 32, 0]);
        head.extend((len as u32).to_le_bytes());
        head.extend(((6 + 16 * sizes.len() + body.len()) as u32).to_le_bytes());
        for v in [40, n, n * 2, 1 | 32 << 16, 0, 0, 0, 0, 0, 0] {
            body.extend(v.to_le_bytes());
        }
        px.chunks_exact(n as usize * 4).rev().for_each(|row| body.extend(row));
        body.extend(mask);
    }
    head.extend(body);
    let ico = std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("app.ico");
    std::fs::write(&ico, head).unwrap();
    winresource::WindowsResource::new().set_icon(ico.to_str().unwrap()).compile().unwrap();
}
