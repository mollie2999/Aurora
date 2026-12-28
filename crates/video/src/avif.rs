//! AVIF pictures as PNG. Steam keeps the pictures in the descriptions of games
//! and many items of its Points Shop in this format only, and nothing else in
//! the app can read it. The system's `ffmpeg` program can.

/// Bigger files are refused, and so are pictures of more than 4096 x 4096.
const MAX_BYTES: usize = 16 << 20;
#[cfg(not(windows))]
const MAX_PIXELS: &str = "16777216";
#[cfg(not(windows))]
const PATIENCE: std::time::Duration = std::time::Duration::from_secs(10);

/// Whether [`to_png`] can do anything here.
pub fn supported() -> bool {
    cfg!(not(windows)) && crate::supported()
}

/// Whether a file begins like an AVIF picture.
pub fn is_avif(data: &[u8]) -> bool {
    data.get(4..8) == Some(b"ftyp") && matches!(data.get(8..12), Some(b"avif" | b"avis"))
}

/// The same picture as PNG. It runs `ffmpeg` and waits for it.
pub fn to_png(data: &[u8]) -> Result<Vec<u8>, String> {
    if data.len() > MAX_BYTES {
        return Err("the picture is too large".into());
    }
    convert(data)
}

#[cfg(windows)]
fn convert(_: &[u8]) -> Result<Vec<u8>, String> {
    Err("AVIF pictures can't be shown on Windows".into())
}

#[cfg(not(windows))]
fn convert(data: &[u8]) -> Result<Vec<u8>, String> {
    const ALPHA: &[u8] = b"auxiliary:alpha";
    // ffmpeg goes back in the file for its parts, which a pipe alone allows in the last 64 KB only.
    let mut args = vec!["-protocol_whitelist", "cache,pipe", "-max_pixels", MAX_PIXELS, "-f", "mov", "-i", "cache:pipe:0"];
    // What is transparent stands in a second picture. Older versions of ffmpeg leave it out unasked.
    if data[..data.len().min(4096)].windows(ALPHA.len()).any(|w| w == ALPHA) {
        args.extend(["-filter_complex", "[0:v:0][0:v:1]alphamerge"]);
    }
    args.extend(["-frames:v", "1", "-pix_fmt", "rgba", "-c:v", "png", "-f", "image2pipe", "pipe:1"]);
    let args: Vec<String> = args.into_iter().map(String::from).collect();
    let mut proc = crate::ffdec::Proc::spawn(&args, 1 << 16, None)?;
    // It can be done before it has read everything. The picture tells whether it went well.
    let _ = proc.write(data);
    let mut png = Vec::new();
    proc.finish(PATIENCE, |part| png.extend(part));
    // The last part of every PNG has this name.
    if png.starts_with(b"\x89PNG") && png.len() > 12 && png[png.len() - 8..].starts_with(b"IEND") { Ok(png) } else { Err("ffmpeg can't read this picture".into()) }
}

#[cfg(all(test, not(windows)))]
mod tests {
    use super::*;
    use std::process::Command;

    /// A picture of 48 x 32, red with a transparent right half, made by ffmpeg. None where it can't.
    fn picture(alpha: bool) -> Option<Vec<u8>> {
        let filter = if alpha { "[0:v]split[a][b];[b]lutrgb=r=255:g=255:b=255,drawbox=x=24:w=24:h=32:c=black:t=fill,format=gray[m]" } else { "[0:v]null[a]" };
        let maps: &[&str] = if alpha { &["-map", "[a]", "-map", "[m]"] } else { &["-map", "[a]"] };
        make(&[&["-i", "color=red:s=48x32,format=gbrp", "-filter_complex", filter], maps].concat())
    }

    fn make(what: &[&str]) -> Option<Vec<u8>> {
        static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let count = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let file = std::env::temp_dir().join(format!("aurora-avif-{}-{count}.avif", std::process::id()));
        let mut make = Command::new("ffmpeg");
        make.args(["-v", "error", "-y", "-f", "lavfi"]).args(what);
        let made = make.args(["-frames:v", "1", "-c:v", "libaom-av1", "-still-picture", "1", "-cpu-used", "8", "-crf", "10"]).arg(&file).status();
        let bytes = made.ok().filter(|s| s.success()).and_then(|_| std::fs::read(&file).ok());
        let _ = std::fs::remove_file(file);
        bytes
    }

    #[test]
    fn an_avif_becomes_a_png() {
        let Some(plain) = picture(false) else { return };
        assert!(is_avif(&plain) && !is_avif(b"\x89PNG") && !is_avif(b""));
        let png = to_png(&plain).unwrap();
        // Width and height stand behind the name of the first part.
        assert_eq!(&png[16..24], &[0, 0, 0, 48, 0, 0, 0, 32]);
        if let Some(alpha) = picture(true) {
            assert_eq!(png[25], 6, "with transparency");
            assert_eq!(&to_png(&alpha).unwrap()[16..24], &[0, 0, 0, 48, 0, 0, 0, 32]);
        }
        assert!(to_png(&plain[..plain.len() / 2]).is_err() && to_png(b"text").is_err());
        assert!(to_png(&vec![0; MAX_BYTES + 1]).is_err());
    }

    /// More than fits in a pipe.
    #[test]
    fn a_large_avif_becomes_a_png_too() {
        let Some(large) = make(&["-i", "testsrc2=s=640x480,noise=alls=100,format=yuv420p"]) else { return };
        assert!(large.len() > 1 << 17, "{} bytes", large.len());
        assert_eq!(&to_png(&large).unwrap()[16..24], &[0, 0, 2, 128, 0, 0, 1, 224]);
    }
}
