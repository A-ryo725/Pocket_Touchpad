//! The pixels of an app's icon, as the settings window is given them.

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Icon {
    pub width: u32,
    pub height: u32,
    /// Row after row from the top, with colours not multiplied by alpha.
    pub rgba: Vec<u8>,
}

/// From Windows' premultiplied BGRA. Without any alpha at all it is taken as
/// opaque.
pub fn from_bgra(width: u32, height: u32, bgra: &[u8]) -> Option<Icon> {
    let length = (width as usize)
        .checked_mul(height as usize)?
        .checked_mul(4)?;
    if bgra.len() != length {
        return None;
    }
    let (pixels, _) = bgra.as_chunks::<4>();
    // Old icons have no alpha, and Windows then leaves all of it zero.
    let opaque = pixels.iter().all(|&[.., alpha]| alpha == 0);
    let rgba = pixels
        .iter()
        .flat_map(|&[blue, green, red, alpha]| match alpha {
            0 if opaque => [red, green, blue, 255],
            0 => [0; 4],
            _ => {
                let alpha = u32::from(alpha);
                let plain =
                    |colour: u8| ((u32::from(colour) * 255 + alpha / 2) / alpha).min(255) as u8;
                [plain(red), plain(green), plain(blue), alpha as u8]
            }
        })
        .collect();
    Some(Icon {
        width,
        height,
        rgba,
    })
}

impl Icon {
    /// width, height (u32, Little Endian), then RGBA.
    pub fn to_bytes(&self) -> Vec<u8> {
        [
            &self.width.to_le_bytes()[..],
            &self.height.to_le_bytes(),
            &self.rgba,
        ]
        .concat()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rgba(bgra: &[u8]) -> Vec<u8> {
        from_bgra(bgra.len() as u32 / 4, 1, bgra).unwrap().rgba
    }

    #[test]
    fn blue_and_red_change_places() {
        assert_eq!(rgba(&[10, 20, 30, 255]), [30, 20, 10, 255]);
    }

    #[test]
    fn a_colour_is_divided_out_of_its_alpha_and_stops_at_255() {
        // Half: 64 was 127.5, 32 was 63.75, 128 was all there is.
        assert_eq!(rgba(&[64, 32, 128, 128]), [255, 64, 128, 128]);
        // More than the alpha is more than all.
        assert_eq!(rgba(&[200, 100, 101, 100]), [255, 255, 255, 100]);
    }

    #[test]
    fn a_clear_pixel_among_others_is_nothing() {
        assert_eq!(
            rgba(&[9, 9, 9, 0, 1, 2, 3, 255]),
            [0, 0, 0, 0, 3, 2, 1, 255]
        );
    }

    #[test]
    fn without_any_alpha_it_is_opaque() {
        assert_eq!(
            rgba(&[10, 20, 30, 0, 1, 2, 3, 0]),
            [30, 20, 10, 255, 3, 2, 1, 255]
        );
    }

    #[test]
    fn a_length_that_does_not_fit_the_size_is_refused() {
        assert!(from_bgra(2, 2, &[0; 16]).is_some());
        for length in [0, 12, 15, 17, 20] {
            assert!(from_bgra(2, 2, &vec![0; length]).is_none(), "{length}");
        }
        assert!(from_bgra(u32::MAX, u32::MAX, &[0; 4]).is_none());
    }

    #[test]
    fn the_size_comes_before_the_pixels() {
        let icon = Icon {
            width: 0x0102,
            height: 1,
            rgba: vec![5, 6, 7, 8],
        };
        assert_eq!(icon.to_bytes(), [2, 1, 0, 0, 1, 0, 0, 0, 5, 6, 7, 8]);
    }
}
