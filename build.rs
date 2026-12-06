use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

const GLYPH_0: [&str; 9] = [
    ".###.", "##.##", "##.##", "##.##", "##.##", "##.##", "##.##", "##.##", ".###.",
];

const GLYPH_1: [&str; 9] = [
    "..##.", ".###.", "####.", "..##.", "..##.", "..##.", "..##.", "..##.", "#####",
];

/// Tamanhos (px) gerados no .ico. Todos múltiplos de 8, como o formato
/// BMP/DIB do AND mask exige. O Windows escolhe a entrada mais próxima do
/// tamanho de exibição (barra de tarefas, Explorer, Alt+Tab, HiDPI).
const ICO_SIZES: [usize; 5] = [16, 24, 32, 48, 64];

fn draw_glyph(
    rgba: &mut [u8],
    size: usize,
    glyph: &[&str; 9],
    ox: usize,
    oy: usize,
    scale: usize,
    color: [u8; 4],
) {
    for (gy, row) in glyph.iter().enumerate() {
        for (gx, ch) in row.chars().enumerate() {
            if ch != '#' {
                continue;
            }
            for sy in 0..scale {
                for sx in 0..scale {
                    let x = ox + gx * scale + sx;
                    let y = oy + gy * scale + sy;
                    if x < size && y < size {
                        let idx = (y * size + x) * 4;
                        rgba[idx..idx + 4].copy_from_slice(&color);
                    }
                }
            }
        }
    }
}

/// Desenha a arte (fundo + borda + glifos "01") num quadrado `size`x`size`.
/// Em 32x32 reproduz exatamente a arte original: escala 2, glifos em
/// (5, 7) e (17, 7).
fn generate_rgba_for(size: usize) -> Vec<u8> {
    let mut rgba = vec![0u8; size * size * 4];
    let bg = [15u8, 23, 42, 255]; // #0F172A
    let border = [6u8, 182, 212, 255]; // #06B6D4
    let inner_border = [14u8, 116, 144, 255];
    let fg = [34u8, 211, 238, 255]; // #22D3EE

    // Margem dos cantos arredondados (2 em 32px, proporcional nos demais).
    let margin = (size / 16).max(1);
    let last = size - 1;

    for y in 0..size {
        for x in 0..size {
            // Rounded corners: só pula o pixel quando AMBAS as coordenadas
            // estão na faixa da margem (os blocos dos cantos).
            let corner =
                !(margin..size - margin).contains(&x) && !(margin..size - margin).contains(&y);
            if corner {
                continue;
            }
            let is_outer = x == 0
                || x == last
                || y == 0
                || y == last
                || ((x == 1 || x == last - 1) && (y == margin || y == last - margin))
                || ((y == 1 || y == last - 1) && (x == margin || x == last - margin));
            let is_inner = x == 1 || x == last - 1 || y == 1 || y == last - 1;
            let px = if is_outer {
                border
            } else if is_inner {
                inner_border
            } else {
                bg
            };
            let idx = (y * size + x) * 4;
            rgba[idx..idx + 4].copy_from_slice(&px);
        }
    }

    // Maior escala inteira em que os dois glifos (11 unidades de largura
    // com o vão, 9 de altura) cabem com 1px de respiro de cada lado.
    let scale = ((size - 2) / 11).max(1);
    let total_w = 11 * scale;
    let ox0 = (size - total_w) / 2;
    let ox1 = ox0 + 6 * scale;
    let oy = (size - 9 * scale) / 2;
    draw_glyph(&mut rgba, size, &GLYPH_0, ox0, oy, scale, fg);
    draw_glyph(&mut rgba, size, &GLYPH_1, ox1, oy, scale, fg);
    rgba
}

/// RGBA 32x32 incluído pelo binário via `include_bytes!` (OUT_DIR/icon.rgba)
/// para o ícone da janela egui. Este contrato NÃO muda: sempre 32x32.
fn generate_rgba() -> Vec<u8> {
    generate_rgba_for(32)
}

/// Um BITMAPINFOHEADER + XOR (BGRA bottom-up) + AND mask de um tamanho.
fn generate_dib(size: usize, rgba: &[u8]) -> Vec<u8> {
    let xor_size = size * size * 4;
    let and_size = (size / 8) * size;
    let dib_size = 40 + xor_size + and_size;

    let mut dib = Vec::with_capacity(dib_size);
    // BITMAPINFOHEADER
    dib.extend_from_slice(&40u32.to_le_bytes()); // biSize
    dib.extend_from_slice(&(size as i32).to_le_bytes()); // biWidth
    dib.extend_from_slice(&((size * 2) as i32).to_le_bytes()); // biHeight (XOR + AND)
    dib.extend_from_slice(&1u16.to_le_bytes()); // biPlanes
    dib.extend_from_slice(&32u16.to_le_bytes()); // biBitCount
    dib.extend_from_slice(&0u32.to_le_bytes()); // biCompression (BI_RGB)
    dib.extend_from_slice(&((xor_size + and_size) as u32).to_le_bytes());
    dib.extend_from_slice(&0i32.to_le_bytes());
    dib.extend_from_slice(&0i32.to_le_bytes());
    dib.extend_from_slice(&0u32.to_le_bytes());
    dib.extend_from_slice(&0u32.to_le_bytes());

    // Bottom-up BGRA pixels
    for y in (0..size).rev() {
        for x in 0..size {
            let idx = (y * size + x) * 4;
            dib.push(rgba[idx + 2]); // B
            dib.push(rgba[idx + 1]); // G
            dib.push(rgba[idx]); // R
            dib.push(rgba[idx + 3]); // A
        }
    }

    // 1-bit AND mask (all 0 since alpha channel handles transparency)
    dib.resize(dib.len() + and_size, 0);
    dib
}

/// .ico com uma entrada DIB para cada tamanho de `ICO_SIZES`.
fn generate_ico() -> Vec<u8> {
    let dibs: Vec<(usize, Vec<u8>)> = ICO_SIZES
        .iter()
        .map(|&size| (size, generate_dib(size, &generate_rgba_for(size))))
        .collect();

    let header_size = 6 + 16 * dibs.len();
    let total: usize = header_size + dibs.iter().map(|(_, d)| d.len()).sum::<usize>();
    let mut ico = Vec::with_capacity(total);

    // ICONDIR
    ico.extend_from_slice(&0u16.to_le_bytes()); // reserved
    ico.extend_from_slice(&1u16.to_le_bytes()); // type = 1 (ICO)
    ico.extend_from_slice(&(dibs.len() as u16).to_le_bytes()); // count

    // ICONDIRENTRYs
    let mut offset = header_size as u32;
    for (size, dib) in &dibs {
        ico.push(*size as u8); // width (todos < 256)
        ico.push(*size as u8); // height
        ico.push(0); // color count
        ico.push(0); // reserved
        ico.extend_from_slice(&1u16.to_le_bytes()); // planes
        ico.extend_from_slice(&32u16.to_le_bytes()); // bpp
        ico.extend_from_slice(&(dib.len() as u32).to_le_bytes()); // bytes in res
        ico.extend_from_slice(&offset.to_le_bytes()); // offset
        offset += dib.len() as u32;
    }

    // DIBs
    for (_, dib) in &dibs {
        ico.extend_from_slice(dib);
    }
    ico
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR missing"));
    let rgba = generate_rgba();
    let ico = generate_ico();

    let rgba_path = out_dir.join("icon.rgba");
    let ico_path = out_dir.join("icon.ico");
    let rc_path = out_dir.join("icon.rc");
    let res_path = out_dir.join("icon_res.o");

    fs::write(&rgba_path, &rgba).expect("write icon.rgba");
    fs::write(&ico_path, &ico).expect("write icon.ico");

    let ico_slash = ico_path.to_string_lossy().replace('\\', "/");
    fs::write(&rc_path, format!("1 ICON \"{ico_slash}\"\n")).expect("write icon.rc");

    match Command::new("windres")
        .arg("-i")
        .arg(&rc_path)
        .arg("-o")
        .arg(&res_path)
        .output()
    {
        Ok(out) if out.status.success() => {
            println!("cargo:rustc-link-arg={}", res_path.display());
        }
        Ok(out) => {
            println!(
                "cargo:warning=windres falhou ao compilar icon.rc: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
        Err(e) => {
            println!("cargo:warning=windres não encontrado ({e}); ícone .ico não embutido.");
        }
    }
}
