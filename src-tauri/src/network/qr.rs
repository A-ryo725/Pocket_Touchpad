use qrcode::render::svg;
use qrcode::QrCode;

pub fn qr_svg(url: &str) -> String {
    QrCode::new(url)
        .expect("a connection URL fits in a QR code")
        .render::<svg::Color>()
        .min_dimensions(320, 320)
        .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qr_is_svg() {
        let url = format!("http://192.168.100.200:47800/?t={}", "f".repeat(64));
        let svg = qr_svg(&url);
        assert!(svg.starts_with("<?xml") && svg.contains("<svg"), "{svg}");
        assert!(svg.ends_with("</svg>"));
        assert_ne!(svg, qr_svg("http://192.168.100.200:47800/?t=0"));
    }
}
