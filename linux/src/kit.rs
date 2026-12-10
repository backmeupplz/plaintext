//! The Emergency Kit (the same page as Android's and Apple's): Secret Key, server, username, a blank line for the
//! password, and the sign-in QR code for a new device. Drawn with Cairo into the PDF the person saves, the print
//! job, or the bytes attached to the account's login. Also reading a QR code out of an image.

use gtk::gdk;
use gtk::pango;
use gtk::prelude::*;
use pangocairo::functions as pc;

const W: f64 = 612.0;
const H: f64 = 792.0;

/// The kit as text, for a password manager or a note: everything but the password and the QR code.
pub fn text(secret_key: &str, server: &str, username: &str) -> String {
    format!("Plaintext Emergency Kit\nServer: {server}\nUsername: {username}\nSecret Key: {secret_key}")
}

fn layout(cr: &cairo::Context, text: &str, font: &str, width: f64) -> pango::Layout {
    let l = pc::create_layout(cr);
    l.set_font_description(Some(&pango::FontDescription::from_string(font)));
    l.set_width((width * pango::SCALE as f64) as i32);
    l.set_wrap(pango::WrapMode::WordChar);
    l.set_text(text);
    l
}

/// Draw `text` at (x, y) and return the y under it.
fn para(cr: &cairo::Context, text: &str, font: &str, rgb: (f64, f64, f64), x: f64, y: f64, width: f64) -> f64 {
    let l = layout(cr, text, font, width);
    cr.set_source_rgb(rgb.0, rgb.1, rgb.2);
    cr.move_to(x, y);
    pc::show_layout(cr, &l);
    y + l.pixel_size().1 as f64
}

const BLACK: (f64, f64, f64) = (0.0, 0.0, 0.0);
const GRAY: (f64, f64, f64) = (0.4, 0.4, 0.373);
const GREEN: (f64, f64, f64) = (0.122, 0.478, 0.302);

/// One page, 612 × 792 points (US Letter, which also prints on A4 with the margins it leaves).
pub fn draw(cr: &cairo::Context, secret_key: &str, server: &str, username: &str) {
    cr.set_source_rgb(1.0, 1.0, 1.0);
    cr.paint().ok();
    let left = 48.0;
    let width = W - 96.0;
    let mut y = 48.0;
    let plain = layout(cr, "plain", "Monospace Bold 22", width);
    cr.set_source_rgb(BLACK.0, BLACK.1, BLACK.2);
    cr.move_to(left, y);
    pc::show_layout(cr, &plain);
    let pw = plain.pixel_size().0 as f64;
    para(cr, "text", "Monospace Bold 22", GREEN, left + pw, y, width);
    let title = layout(cr, "Emergency Kit", "Sans Bold 15", width);
    cr.set_source_rgb(BLACK.0, BLACK.1, BLACK.2);
    cr.move_to(W - 48.0 - title.pixel_size().0 as f64, y + 4.0);
    pc::show_layout(cr, &title);
    y += 36.0;
    let date = glib_date();
    y = para(cr, &format!("Created for {username} on {date}."), "Sans 9", GRAY, left, y, width) + 14.0;
    y = para(
        cr,
        "Your Secret Key and your password together open your account. Nobody can recover them for you, not even whoever runs your server. Keep this page somewhere safe, like with your passport.",
        "Sans 10",
        BLACK,
        left,
        y,
        width,
    ) + 20.0;
    let row = |name: &str, value: &str, y: &mut f64| {
        para(cr, name, "Sans Bold 7.5", GRAY, left, *y, width);
        *y = para(cr, value, "Monospace 11", BLACK, left, *y + 14.0, width) + 14.0;
    };
    row("SERVER", server, &mut y);
    row("USERNAME", username, &mut y);
    para(cr, "SECRET KEY", "Sans Bold 7.5", GRAY, left, y, width);
    let key = layout(cr, secret_key, "Monospace Bold 14", width - 24.0);
    let kh = key.pixel_size().1 as f64;
    cr.set_source_rgb(0.937, 0.933, 0.906);
    cr.rectangle(left, y + 16.0, width, kh + 24.0);
    cr.fill().ok();
    cr.set_source_rgb(BLACK.0, BLACK.1, BLACK.2);
    cr.move_to(left + 12.0, y + 28.0);
    pc::show_layout(cr, &key);
    y += 16.0 + kh + 24.0 + 24.0;
    para(cr, "PASSWORD", "Sans Bold 7.5", GRAY, left, y, width);
    cr.set_source_rgb(BLACK.0, BLACK.1, BLACK.2);
    cr.set_line_width(1.0);
    cr.move_to(left, y + 50.0);
    cr.line_to(left + width, y + 50.0);
    cr.stroke().ok();
    y = para(cr, "Write it here, by hand, only if you keep this page locked away.", "Sans 7.5", GRAY, left, y + 56.0, width) + 28.0;
    draw_qr(cr, &plaintext_ffi::device_code(server.into(), username.into(), secret_key.into()), left, y, 130.0);
    let tx = left + 148.0;
    let ty = para(cr, "Sign in on a new device", "Sans Bold 10", BLACK, tx, y, width - 148.0) + 6.0;
    para(
        cr,
        "Choose Sign in, then Scan from another device, and scan this code. It holds your server, username and Secret Key, but not your password.",
        "Sans 9",
        BLACK,
        tx,
        ty,
        width - 148.0,
    );
}

fn glib_date() -> String {
    gtk::glib::DateTime::now_local().ok().and_then(|d| d.format("%B %-d, %Y").ok()).map(|s| s.to_string()).unwrap_or_default()
}

/// A QR code, black on white, `size` points square with a quiet zone inside.
pub fn draw_qr(cr: &cairo::Context, text: &str, x: f64, y: f64, size: f64) {
    let Ok(code) = qrcode::QrCode::with_error_correction_level(text, qrcode::EcLevel::M) else { return };
    let n = code.width();
    let cell = size / (n + 8) as f64;
    cr.set_source_rgb(1.0, 1.0, 1.0);
    cr.rectangle(x, y, size, size);
    cr.fill().ok();
    cr.set_source_rgb(0.0, 0.0, 0.0);
    for (i, c) in code.to_colors().iter().enumerate() {
        if *c == qrcode::Color::Dark {
            cr.rectangle(x + (4 + i % n) as f64 * cell, y + (4 + i / n) as f64 * cell, cell, cell);
        }
    }
    cr.fill().ok();
}

/// The kit as PDF bytes: for the file the person saves and the login saved in the vault at signup.
pub fn pdf(secret_key: &str, server: &str, username: &str) -> Option<Vec<u8>> {
    let surface = cairo::PdfSurface::for_stream(W, H, Vec::<u8>::new()).ok()?;
    {
        let cr = cairo::Context::new(&surface).ok()?;
        draw(&cr, secret_key, server, username);
        cr.show_page().ok()?;
    }
    let out = surface.finish_output_stream().ok()?;
    out.downcast::<Vec<u8>>().ok().map(|b| *b)
}

/// Save the kit's PDF where the person picked, readable only by them (it holds the Secret Key).
pub fn save(path: &std::path::Path, secret_key: &str, server: &str, username: &str) -> bool {
    let Some(bytes) = pdf(secret_key, server, username) else { return false };
    let ok = crate::store::write_owner_only(path, &bytes).is_ok();
    if ok {
        mark_saved(secret_key);
    }
    ok
}

thread_local! {
    /// Kits saved or printed since Plaintext started, by a hash of their Secret Key (a same-named account made again
    /// has a new one).
    static SAVED: std::cell::RefCell<std::collections::HashSet<u64>> = Default::default();
}

fn key_hash(secret_key: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    secret_key.hash(&mut h);
    h.finish()
}

fn mark_saved(secret_key: &str) {
    SAVED.with_borrow_mut(|s| s.insert(key_hash(secret_key)));
}

/// Saved as a PDF or printed since Plaintext started (copied as text doesn't count: the clipboard is cleared).
pub fn saved(secret_key: &str) -> bool {
    SAVED.with_borrow(|s| s.contains(&key_hash(secret_key)))
}

/// The system's print dialog, drawing the kit straight into the job (no file in between).
pub fn print(parent: &impl IsA<gtk::Window>, secret_key: &str, server: &str, username: &str) -> bool {
    let op = gtk::PrintOperation::new();
    op.set_n_pages(1);
    op.set_job_name("Plaintext Emergency Kit");
    op.set_unit(gtk::Unit::Points);
    let (sk, sv, u) = (secret_key.to_string(), server.to_string(), username.to_string());
    op.connect_draw_page(move |_, ctx, _| {
        let cr = ctx.cairo_context();
        // Scale the Letter page to whatever paper the printer has.
        let s = (ctx.width() / W).min(ctx.height() / H);
        cr.scale(s, s);
        draw(&cr, &sk, &sv, &u);
    });
    // Preview also ends the dialog with Apply, but nothing was printed.
    let previewed = std::rc::Rc::new(std::cell::Cell::new(false));
    let p = previewed.clone();
    op.connect_preview(move |_, _, _, _| {
        p.set(true);
        false
    });
    let ok = matches!(op.run(gtk::PrintOperationAction::PrintDialog, Some(parent)), Ok(gtk::PrintOperationResult::Apply))
        && !previewed.get();
    if ok {
        mark_saved(secret_key);
    }
    ok
}

/// The text of the first QR code in an image file, if any.
pub fn read_qr(texture: &gdk::Texture) -> Option<String> {
    let (w, h) = (texture.width() as usize, texture.height() as usize);
    let stride = w * 4;
    let mut px = vec![0u8; stride * h];
    texture.download(&mut px, stride);
    // B8G8R8A8 premultiplied, on white so a transparent background reads as light.
    let luma = |x: usize, y: usize| {
        let p = &px[y * stride + x * 4..][..4];
        let a = p[3] as u32;
        let v = (p[2] as u32 * 299 + p[1] as u32 * 587 + p[0] as u32 * 114) / 1000 + (255 - a);
        v.min(255) as u8
    };
    let mut img = rqrr::PreparedImage::prepare_from_greyscale(w, h, luma);
    img.detect_grids().into_iter().find_map(|g| g.decode().ok().map(|(_, s)| s))
}

/// Pick an image (a photo, a screenshot) and read the QR code in it: `done` gets its text, or None when there's none.
/// Nothing when the picker is cancelled.
pub fn choose_qr_image(from: &impl IsA<gtk::Widget>, done: impl Fn(Option<String>) + 'static) {
    let d = gtk::FileDialog::new();
    let filter = gtk::FileFilter::new();
    filter.add_pixbuf_formats();
    filter.set_name(Some("Images"));
    let filters = gtk::gio::ListStore::new::<gtk::FileFilter>();
    filters.append(&filter);
    d.set_filters(Some(&filters));
    let win = from.root().and_downcast::<gtk::Window>();
    d.open(win.as_ref(), gtk::gio::Cancellable::NONE, move |r| {
        let Ok(file) = r else { return };
        done(gdk::Texture::from_file(&file).ok().and_then(|t| read_qr(&t)));
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_saved_kit_is_remembered_for_its_secret_key_only() {
        let path = std::env::temp_dir().join(format!("plaintext-kit-test-{}.pdf", std::process::id()));
        let (sk, other) = ("A1-ABCDEF-GHIJKL-MNOPQR-STUVWX-YZ2345-6789AB", "A1-ZZZZZZ-GHIJKL-MNOPQR-STUVWX-YZ2345-6789AB");
        assert!(!super::saved(sk));
        assert!(super::save(&path, sk, "https://vault.example.com", "sam"));
        let _ = std::fs::remove_file(&path);
        assert!(super::saved(sk));
        assert!(!super::saved(other));
    }

    #[test]
    fn kit_pdf_draws_and_its_qr_reads_back() {
        let pdf = super::pdf("A1-ABCDEF-GHIJKL-MNOPQR-STUVWX-YZ2345-6789AB", "https://vault.example.com", "alex").unwrap();
        assert!(pdf.starts_with(b"%PDF"));
        // The QR code alone, drawn to pixels and read back.
        let s = cairo::ImageSurface::create(cairo::Format::Rgb24, 300, 300).unwrap();
        let text = plaintext_ffi::device_code("https://vault.example.com".into(), "alex".into(), "A1-ABCDEF".into());
        {
            let cr = cairo::Context::new(&s).unwrap();
            super::draw_qr(&cr, &text, 0.0, 0.0, 300.0);
        }
        s.flush();
        let stride = s.stride() as usize;
        let data = s.take_data().unwrap();
        let mut img = rqrr::PreparedImage::prepare_from_greyscale(300, 300, |x, y| data[y * stride + x * 4 + 1]);
        let read = img.detect_grids().into_iter().find_map(|g| g.decode().ok().map(|(_, s)| s));
        assert_eq!(read.as_deref(), Some(text.as_str()));
    }
}
