//! The Emergency Kit as a one-page PDF, the page the apps draw (linux/src/kit.rs): Secret Key,
//! server, username, a blank line for the password and the sign-in QR code. The web app has no
//! drawing library to make one, so it's written out by hand: PDF's built-in Helvetica and Courier
//! (nothing embedded), the QR code as filled squares.

const W: f64 = 612.0; // US Letter, which also prints on A4 with the margins it leaves
const H: f64 = 792.0;
const LEFT: f64 = 48.0;
const WIDTH: f64 = W - 96.0;
const BLACK: (f64, f64, f64) = (0.0, 0.0, 0.0);
const GRAY: (f64, f64, f64) = (0.4, 0.4, 0.373);
const GREEN: (f64, f64, f64) = (0.122, 0.478, 0.302);

/// The page's drawing operators, placed from the top left as the apps' are.
#[derive(Default)]
struct Page(String);

/// Fonts by resource name: Helvetica, Helvetica-Bold, Courier, Courier-Bold. `width`: an
/// average glyph's width in ems, for wrapping (Courier's is exact).
// ponytail: wraps by an average Helvetica width, not per-glyph metrics; the text here is short prose.
const SANS: (&str, f64) = ("F1", 0.52);
const BOLD: (&str, f64) = ("F2", 0.58);
const MONO: (&str, f64) = ("F3", 0.6);
const MONO_BOLD: (&str, f64) = ("F4", 0.6);

impl Page {
    fn rgb(&mut self, (r, g, b): (f64, f64, f64), op: &str) {
        self.0.push_str(&format!("{r} {g} {b} {op}\n"));
    }

    /// `text` wrapped to `width`, its first line's top at `top`; gives the y under it.
    fn para(&mut self, (font, size, rgb): ((&str, f64), f64, (f64, f64, f64)), x: f64, top: f64, width: f64, text: &str) -> f64 {
        self.rgb(rgb, "rg");
        let line = size * 1.3;
        let mut y = top;
        for l in wrap(text, (width / (size * font.1)) as usize) {
            self.0.push_str(&format!("BT /{} {size} Tf {x} {:.2} Td ({}) Tj ET\n", font.0, H - y - size * 0.9, escape(&l)));
            y += line;
        }
        y
    }

    fn rect(&mut self, rgb: (f64, f64, f64), x: f64, top: f64, w: f64, h: f64) {
        self.rgb(rgb, "rg");
        self.0.push_str(&format!("{x} {:.2} {w} {h} re f\n", H - top - h));
    }

    /// A QR code, black on white, `size` points square with its quiet zone inside.
    fn qr(&mut self, text: &str, x: f64, top: f64, size: f64) {
        let Ok(code) = qrcode::QrCode::with_error_correction_level(text, qrcode::EcLevel::M) else {
            return;
        };
        let n = code.width();
        let cell = size / (n + 8) as f64;
        self.rect((1.0, 1.0, 1.0), x, top, size, size);
        self.rgb(BLACK, "rg");
        for (i, c) in code.to_colors().iter().enumerate() {
            if *c == qrcode::Color::Dark {
                let (cx, cy) = (x + (4 + i % n) as f64 * cell, top + (4 + i / n) as f64 * cell);
                self.0.push_str(&format!("{cx:.3} {:.3} {cell:.3} {cell:.3} re\n", H - cy - cell));
            }
        }
        self.0.push_str("f\n");
    }
}

/// Lines of at most `max` characters, broken at spaces where it can and inside a word (a long
/// server address) where it must.
fn wrap(text: &str, max: usize) -> Vec<String> {
    let max = max.max(1);
    let mut lines = Vec::new();
    let mut cur = String::new();
    for word in text.split(' ') {
        let mut word: Vec<char> = word.chars().collect();
        if !cur.is_empty() && cur.chars().count() + 1 + word.len() > max {
            lines.push(std::mem::take(&mut cur));
        }
        if !cur.is_empty() {
            cur.push(' ');
        }
        while cur.chars().count() + word.len() > max {
            let take = max - cur.chars().count();
            cur.extend(word.drain(..take));
            lines.push(std::mem::take(&mut cur));
        }
        cur.extend(word);
    }
    lines.push(cur);
    lines
}

/// A PDF string's contents: printable ASCII as itself (`( ) \` escaped), anything else as `?`,
/// since the standard fonts' encoding has no room for it (usernames and the Secret Key are ASCII).
fn escape(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '(' | ')' | '\\' => format!("\\{c}"),
            ' '..='~' => c.to_string(),
            _ => "?".into(),
        })
        .collect()
}

/// The kit's PDF, made on `date` (as people read it, "December 3, 2026").
pub fn pdf(secret_key: &str, server: &str, username: &str, date: &str) -> Vec<u8> {
    let mut p = Page::default();
    p.rect((1.0, 1.0, 1.0), 0.0, 0.0, W, H);
    let mut y = 48.0;
    p.para((MONO_BOLD, 22.0, BLACK), LEFT, y, WIDTH, "plain");
    p.para((MONO_BOLD, 22.0, GREEN), LEFT + 5.0 * 0.6 * 22.0, y, WIDTH, "text");
    // "Emergency Kit" in Helvetica-Bold 15 is 105 points wide: right-aligned.
    p.para((BOLD, 15.0, BLACK), W - 48.0 - 105.0, y + 4.0, WIDTH, "Emergency Kit");
    y += 36.0;
    y = p.para((SANS, 9.0, GRAY), LEFT, y, WIDTH, &format!("Created for {username} on {date}.")) + 14.0;
    y = p.para(
        (SANS, 10.0, BLACK),
        LEFT,
        y,
        WIDTH,
        "Your Secret Key and your password together open your account. Nobody can recover them for you, not even whoever runs your server. Keep this page somewhere safe, like with your passport.",
    ) + 20.0;
    for (name, value) in [("SERVER", server), ("USERNAME", username)] {
        p.para((BOLD, 7.5, GRAY), LEFT, y, WIDTH, name);
        y = p.para((MONO, 11.0, BLACK), LEFT, y + 14.0, WIDTH, value) + 14.0;
    }
    p.para((BOLD, 7.5, GRAY), LEFT, y, WIDTH, "SECRET KEY");
    let lines = wrap(secret_key, ((WIDTH - 24.0) / (14.0 * 0.6)) as usize).len() as f64;
    let kh = lines * 14.0 * 1.3;
    p.rect((0.937, 0.933, 0.906), LEFT, y + 16.0, WIDTH, kh + 24.0);
    p.para((MONO_BOLD, 14.0, BLACK), LEFT + 12.0, y + 28.0, WIDTH - 24.0, secret_key);
    y += 16.0 + kh + 24.0 + 24.0;
    p.para((BOLD, 7.5, GRAY), LEFT, y, WIDTH, "PASSWORD");
    p.rgb(BLACK, "RG");
    p.0.push_str(&format!("1 w {LEFT} {:.2} m {} {:.2} l S\n", H - y - 50.0, LEFT + WIDTH, H - y - 50.0));
    y = p.para((SANS, 7.5, GRAY), LEFT, y + 56.0, WIDTH, "Write it here, by hand, only if you keep this page locked away.") + 28.0;
    p.qr(&plaintext_client::device_code(server, username, secret_key), LEFT, y, 130.0);
    let (tx, tw) = (LEFT + 148.0, WIDTH - 148.0);
    let ty = p.para((BOLD, 10.0, BLACK), tx, y, tw, "Sign in on a new device") + 6.0;
    p.para((SANS, 9.0, BLACK), tx, ty, tw, "Choose Sign in, then Scan from another device, and scan this code. It holds your server, username and Secret Key, but not your password.");
    document(&p.0)
}

/// One page around `content`, with its fonts, the cross-reference table and the trailer.
fn document(content: &str) -> Vec<u8> {
    let font = |name: &str| format!("<< /Type /Font /Subtype /Type1 /BaseFont /{name} /Encoding /WinAnsiEncoding >>");
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
        format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {W} {H}] /Resources << /Font << /F1 4 0 R /F2 5 0 R /F3 6 0 R /F4 7 0 R >> >> /Contents 8 0 R >>"),
        font("Helvetica"),
        font("Helvetica-Bold"),
        font("Courier"),
        font("Courier-Bold"),
        format!("<< /Length {} >>\nstream\n{content}endstream", content.len()),
        "<< /Title (Plaintext Emergency Kit) /Producer (Plaintext) >>".into(),
    ];
    let mut out = String::from("%PDF-1.4\n");
    let mut offsets = Vec::new();
    for (i, o) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.push_str(&format!("{} 0 obj\n{o}\nendobj\n", i + 1));
    }
    let xref = out.len();
    out.push_str(&format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1));
    for o in offsets {
        out.push_str(&format!("{o:010} 00000 n \n"));
    }
    out.push_str(&format!("trailer\n<< /Size {} /Root 1 0 R /Info 9 0 R >>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1));
    out.into_bytes()
}
