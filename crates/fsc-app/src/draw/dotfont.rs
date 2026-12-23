//! A tiny 5x7 dot-matrix font, drawn as circles so the status label
//! matches the visualiser exactly. Unlit dots are drawn faintly, like an LED
//! panel.

use super::Canvas;
use crate::style::Rgb;

pub const ROWS: usize = 7;
pub const COLS: usize = 5;

/// Each row is 5 bits, MSB = leftmost column. Latin with the accents and
/// Cyrillic the status words need (`ui_text`), besides plain A-Z.
fn glyph(c: char) -> [u8; ROWS] {
    let c = c.to_uppercase().next().unwrap_or(c);
    // Cyrillic letters drawn as the Latin ones they look like.
    let same = match c {
        'А' => 'A',
        'В' => 'B',
        'Е' => 'E',
        'К' => 'K',
        'М' => 'M',
        'Н' => 'H',
        'О' => 'O',
        'Р' => 'P',
        'С' => 'C',
        'Т' => 'T',
        'Х' => 'X',
        'І' => 'I',
        c => c,
    };
    more(same).unwrap_or_else(|| basic(same))
}

/// A capital with a mark above: the mark in the top two rows, the letter
/// squeezed into the five below.
fn above(mark: [u8; 2], body: [u8; 5]) -> [u8; ROWS] {
    [mark[0], mark[1], body[0], body[1], body[2], body[3], body[4]]
}

/// A capital with a mark below (cedilla, comma, ogonek).
fn below(body: [u8; 5], mark: [u8; 2]) -> [u8; ROWS] {
    [body[0], body[1], body[2], body[3], body[4], mark[0], mark[1]]
}

fn more(c: char) -> Option<[u8; ROWS]> {
    const A: [u8; 5] = [0b01110, 0b10001, 0b11111, 0b10001, 0b10001];
    const C: [u8; 5] = [0b01110, 0b10001, 0b10000, 0b10001, 0b01110];
    const E: [u8; 5] = [0b11111, 0b10000, 0b11110, 0b10000, 0b11111];
    const I: [u8; 5] = [0b01110, 0b00100, 0b00100, 0b00100, 0b01110];
    const O: [u8; 5] = [0b01110, 0b10001, 0b10001, 0b10001, 0b01110];
    const R: [u8; 5] = [0b11110, 0b10001, 0b11110, 0b10010, 0b10001];
    const S: [u8; 5] = [0b01111, 0b10000, 0b01110, 0b00001, 0b11110];
    const T: [u8; 5] = [0b11111, 0b00100, 0b00100, 0b00100, 0b00100];
    const U: [u8; 5] = [0b10001, 0b10001, 0b10001, 0b10001, 0b01110];
    const Y: [u8; 5] = [0b10001, 0b01010, 0b00100, 0b00100, 0b00100];
    const ACUTE: [u8; 2] = [0b00010, 0b00100];
    const CIRCUMFLEX: [u8; 2] = [0b00100, 0b01010];
    const DIAERESIS: [u8; 2] = [0b01010, 0];
    const CARON: [u8; 2] = [0b01010, 0b00100];
    const BREVE: [u8; 2] = [0b10001, 0b01110];
    const CEDILLA: [u8; 2] = [0b00100, 0b01000];
    const OGONEK: [u8; 2] = [0b00010, 0b00001];
    Some(match c {
        'Á' => above(ACUTE, A),
        'Â' => above(CIRCUMFLEX, A),
        'Ä' => above(DIAERESIS, A),
        'Ă' => above(BREVE, A),
        'Å' => [0b00100, 0b01010, 0b00100, 0b01010, 0b10001, 0b11111, 0b10001],
        'Ą' => below(A, OGONEK),
        'Æ' => [0b01111, 0b10100, 0b10100, 0b11111, 0b10100, 0b10100, 0b10111],
        'Ç' => below(C, CEDILLA),
        'Ć' => above(ACUTE, C),
        'É' => above(ACUTE, E),
        'Ê' => above(CIRCUMFLEX, E),
        'Í' => above(ACUTE, I),
        'İ' => above([0b00100, 0], I),
        'Ł' => [0b01000, 0b01000, 0b01010, 0b01100, 0b11000, 0b01000, 0b01111],
        'Ó' => above(ACUTE, O),
        'Ö' => above(DIAERESIS, O),
        'Ø' => [0b01110, 0b10011, 0b10101, 0b10101, 0b10101, 0b11001, 0b01110],
        'Ř' => above(CARON, R),
        'Ś' => above(ACUTE, S),
        'Š' => above(CARON, S),
        'Ş' | 'Ș' => below(S, CEDILLA),
        'Ț' | 'Ţ' => below(T, CEDILLA),
        'Ü' => above(DIAERESIS, U),
        'Ý' => above(ACUTE, Y),
        '¿' => [0b00100, 0, 0b00100, 0b01000, 0b10000, 0b10001, 0b01110],
        'Б' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10001, 0b10001, 0b11110],
        'Г' => [0b11111, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000],
        'Ґ' => [0b00001, 0b11111, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000],
        'Д' => [0b00110, 0b01010, 0b01010, 0b01010, 0b01010, 0b11111, 0b10001],
        'Є' => [0b01110, 0b10001, 0b10000, 0b11100, 0b10000, 0b10001, 0b01110],
        'Ё' => above(DIAERESIS, E),
        'Ж' => [0b10101, 0b10101, 0b01110, 0b00100, 0b01110, 0b10101, 0b10101],
        'З' => [0b01110, 0b10001, 0b00001, 0b00110, 0b00001, 0b10001, 0b01110],
        'И' => [0b10001, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b10001],
        'Й' => [0b01010, 0b00100, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001],
        'Ї' => above(DIAERESIS, I),
        'Л' => [0b00111, 0b01001, 0b01001, 0b01001, 0b01001, 0b01001, 0b10001],
        'П' => [0b11111, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001],
        'У' => [0b10001, 0b10001, 0b10001, 0b01111, 0b00001, 0b10001, 0b01110],
        'Ф' => [0b00100, 0b01110, 0b10101, 0b10101, 0b01110, 0b00100, 0b00100],
        'Ц' => [0b10010, 0b10010, 0b10010, 0b10010, 0b10010, 0b11111, 0b00001],
        'Ч' => [0b10001, 0b10001, 0b10001, 0b01111, 0b00001, 0b00001, 0b00001],
        'Ш' => [0b10101, 0b10101, 0b10101, 0b10101, 0b10101, 0b10101, 0b11111],
        'Щ' => [0b10101, 0b10101, 0b10101, 0b10101, 0b10101, 0b11111, 0b00001],
        'Ъ' => [0b11000, 0b01000, 0b01000, 0b01110, 0b01001, 0b01001, 0b01110],
        'Ы' => [0b10001, 0b10001, 0b10001, 0b11101, 0b10011, 0b10011, 0b11101],
        'Ь' => [0b10000, 0b10000, 0b10000, 0b11110, 0b10001, 0b10001, 0b11110],
        'Э' => [0b01110, 0b10001, 0b00001, 0b00111, 0b00001, 0b10001, 0b01110],
        'Ю' => [0b10010, 0b10101, 0b10101, 0b11101, 0b10101, 0b10101, 0b10010],
        'Я' => [0b01111, 0b10001, 0b10001, 0b01111, 0b00101, 0b01001, 0b10001],
        _ => return None,
    })
}

fn basic(c: char) -> [u8; ROWS] {
    match c {
        'A' => [0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'B' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110],
        'C' => [0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110],
        'D' => [0b11110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b11110],
        'E' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111],
        'F' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000],
        'G' => [0b01110, 0b10001, 0b10000, 0b10111, 0b10001, 0b10001, 0b01111],
        'H' => [0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'I' => [0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        'J' => [0b00111, 0b00010, 0b00010, 0b00010, 0b00010, 0b10010, 0b01100],
        'K' => [0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001],
        'L' => [0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111],
        'M' => [0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001],
        'N' => [0b10001, 0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001],
        'O' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'P' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000],
        'Q' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10101, 0b10010, 0b01101],
        'R' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001],
        'S' => [0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110],
        'T' => [0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100],
        'U' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'V' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100],
        'W' => [0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b10101, 0b01010],
        'X' => [0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001],
        'Y' => [0b10001, 0b10001, 0b01010, 0b00100, 0b00100, 0b00100, 0b00100],
        'Z' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b11111],
        '0' => [0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110],
        '1' => [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        '2' => [0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0b01000, 0b11111],
        '3' => [0b11111, 0b00010, 0b00100, 0b00010, 0b00001, 0b10001, 0b01110],
        '4' => [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010],
        '5' => [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110],
        '6' => [0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110],
        '7' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000],
        '8' => [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110],
        '9' => [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100],
        '.' => [0, 0, 0, 0, 0, 0b01100, 0b01100],
        ':' => [0, 0b01100, 0b01100, 0, 0b01100, 0b01100, 0],
        '-' => [0, 0, 0, 0b11111, 0, 0, 0],
        '!' => [0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0, 0b00100],
        '?' => [0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0, 0b00100],
        '&' => [0b01100, 0b10010, 0b10100, 0b01000, 0b10101, 0b10010, 0b01101],
        '/' => [0, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0],
        _ => [0; ROWS],
    }
}

/// Every letter of `text` has a glyph here (a space needs none).
pub fn draws(text: &str) -> bool {
    text.chars().all(|c| c == ' ' || glyph(c) != [0; ROWS])
}

/// Every status word, in the language shown, can be drawn: else the status
/// line stays in English, not half in one language and half in another.
pub fn draws_status() -> bool {
    fsc_core::Phase::ALL.iter().all(|p| draws(fsc_core::ui_text::tr(p.label())))
}

#[allow(clippy::too_many_arguments)]
/// Draw `text` with its top-left dot centre at (x, y).
pub fn draw(
    cr: &mut Canvas,
    text: &str,
    x: f64,
    y: f64,
    pitch: f64,
    radius: f64,
    on: (Rgb, f64),
    off: (Rgb, f64),
    halo: Option<(Rgb, f64)>,
) {
    for (i, ch) in text.chars().enumerate() {
        let g = glyph(ch);
        let gx = x + (i * (COLS + 1)) as f64 * pitch;
        for (r, bits) in g.iter().enumerate() {
            for c in 0..COLS {
                let lit = bits & (1 << (COLS - 1 - c)) != 0;
                let (col, a) = if lit { on } else { off };
                if a <= 0.0 {
                    continue;
                }
                let (dx, dy) = (gx + c as f64 * pitch, y + r as f64 * pitch);
                if let (true, Some((h, ha))) = (lit, halo) {
                    cr.fill_circle(dx, dy, radius + 1.0, h, ha);
                }
                cr.fill_circle(dx, dy, radius, col, a);
            }
        }
    }
}
