//! Display presets: the fixed size and density of the phone-side virtual display (plan, "Display
//! model"; densities from FINDINGS §2; default and live switching D-012).

use std::fmt;

use crate::{Error, Result};

/// Largest width or height accepted (hardware encoders top out around 4096).
pub const MAX_SIZE: u32 = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Preset {
    pub width: u32,
    pub height: u32,
    pub dpi: u32,
}

impl Preset {
    /// 1920x1200 at 200 dpi: DeX text ≈ macOS text on a 14" MacBook (FINDINGS §2).
    pub const DEFAULT: Preset = Preset { width: 1920, height: 1200, dpi: 200 };

    /// The presets the apps offer, in menu order (FINDINGS §2 "Recommended densities").
    pub const BUILTIN: [Preset; 4] = [
        Preset { width: 1920, height: 1200, dpi: 200 },
        Preset { width: 1920, height: 1080, dpi: 200 },
        Preset { width: 1280, height: 720, dpi: 160 },
        Preset { width: 3840, height: 2160, dpi: 400 },
    ];

    /// Parse `"<w>x<h>/<dpi>"`, the server's own `new_display` syntax (PROTOCOL.md §2.3).
    /// Rejects zero values, odd sizes and sizes above 4096.
    pub fn parse(s: &str) -> Result<Preset> {
        let bad = || Error::InvalidArgument(format!("preset \"{s}\" is not <width>x<height>/<dpi>, e.g. 1920x1200/200"));
        let (size, dpi) = s.trim().split_once('/').ok_or_else(bad)?;
        let (w, h) = size.split_once(['x', 'X']).ok_or_else(bad)?;
        let num = |t: &str| -> Result<u32> {
            if t.is_empty() || !t.bytes().all(|b| b.is_ascii_digit()) {
                return Err(bad());
            }
            t.parse::<u32>().map_err(|_| bad())
        };
        let preset = Preset { width: num(w)?, height: num(h)?, dpi: num(dpi)? };
        preset.validate()?;
        Ok(preset)
    }

    /// The checks [`Preset::parse`] applies: no zero values, even sizes, sizes up to [`MAX_SIZE`].
    pub fn validate(&self) -> Result<()> {
        let Preset { width, height, dpi } = *self;
        if width == 0 || height == 0 || dpi == 0 {
            return Err(Error::InvalidArgument(format!("preset {self}: width, height and dpi must be above 0")));
        }
        if width % 2 != 0 || height % 2 != 0 {
            return Err(Error::InvalidArgument(format!("preset {self}: width and height must be even")));
        }
        if width > MAX_SIZE || height > MAX_SIZE {
            return Err(Error::InvalidArgument(format!("preset {self}: width and height must be at most {MAX_SIZE}")));
        }
        Ok(())
    }

    /// The `new_display=` server argument value.
    pub fn server_arg(&self) -> String {
        format!("{}x{}/{}", self.width, self.height, self.dpi)
    }

    /// Smallest width in dp. Below 600 dp, apps switch to phone layouts (FINDINGS §2).
    pub fn smallest_width_dp(&self) -> u32 {
        self.width.min(self.height) * 160 / self.dpi
    }
}

impl Default for Preset {
    fn default() -> Self {
        Preset::DEFAULT
    }
}

impl fmt::Display for Preset {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}x{}/{}", self.width, self.height, self.dpi)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_server_syntax() {
        assert_eq!(Preset::parse("1920x1200/200").unwrap(), Preset::DEFAULT);
        assert_eq!(Preset::parse(" 1280X720/160 ").unwrap(), Preset { width: 1280, height: 720, dpi: 160 });
        assert_eq!(Preset::parse("3840x2160/400").unwrap().server_arg(), "3840x2160/400");
    }

    #[test]
    fn rejects_bad_input() {
        for s in ["", "1920x1200", "1920/200", "x1200/200", "1920x/200", "1920x1200/", "0x1200/200", "1920x0/200",
            "1920x1200/0", "1921x1200/200", "1920x1201/200", "4098x2160/400", "1920x1200/200/1", "-2x4/1", "+1920x1200/200",
            "1920x1200/abc", "99999999999x2/1"]
        {
            assert!(matches!(Preset::parse(s), Err(Error::InvalidArgument(_))), "{s:?} accepted");
        }
        assert!(Preset::parse("4096x4096/640").is_ok());
    }

    #[test]
    fn builtins_are_valid_and_round_trip() {
        assert_eq!(Preset::BUILTIN[0], Preset::DEFAULT);
        for p in Preset::BUILTIN {
            p.validate().unwrap();
            assert_eq!(Preset::parse(&p.to_string()).unwrap(), p);
            assert!(p.smallest_width_dp() >= 600, "{p}");
        }
        assert_eq!(Preset::DEFAULT.smallest_width_dp(), 960);
    }
}
