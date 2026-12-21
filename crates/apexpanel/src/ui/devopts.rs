//! Yalnız geliştirme (debug) seçenekleri: `--sayfa=`, `--boyut=`, `--tema=`.

#[derive(Debug, Default, PartialEq)]
pub struct DevOpts {
    pub page: Option<i32>,
    pub size: Option<(u32, u32)>,
    pub dark: Option<bool>,
}

/// Komut satırından geliştirme seçeneklerini ayıklar; geçersiz değerler yok sayılır.
pub fn parse(args: &[String]) -> DevOpts {
    let mut out = DevOpts::default();
    for a in args {
        if let Some(v) = a.strip_prefix("--sayfa=") {
            if let Ok(n) = v.parse::<i32>() {
                if (0..=6).contains(&n) {
                    out.page = Some(n);
                }
            }
        } else if let Some(v) = a.strip_prefix("--boyut=") {
            if let Some((w, h)) = v.split_once(['x', 'X']) {
                if let (Ok(w), Ok(h)) = (w.parse::<u32>(), h.parse::<u32>()) {
                    if w > 0 && h > 0 {
                        out.size = Some((w, h));
                    }
                }
            }
        } else if let Some(v) = a.strip_prefix("--tema=") {
            match v {
                "acik" => out.dark = Some(false),
                "koyu" => out.dark = Some(true),
                _ => {}
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_dev_options() {
        let a = |v: &[&str]| parse(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        let o = a(&["--ui", "--sayfa=4", "--boyut=800x540", "--tema=koyu"]);
        assert_eq!(
            (o.page, o.size, o.dark),
            (Some(4), Some((800, 540)), Some(true))
        );
        let bad = a(&["--sayfa=9", "--boyut=800", "--tema=mor"]);
        assert_eq!((bad.page, bad.size, bad.dark), (None, None, None));
        assert_eq!(a(&["--tema=acik"]).dark, Some(false));
    }
}
