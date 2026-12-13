//! Öndeki pencereye göre profil seçimi.

use crate::config::Config;

fn file_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

/// Sabitlenmiş profil > oyun bağı > varsayılan. Var olmayan profile işaret eden bağ yok sayılır.
pub fn select<'a>(cfg: &'a Config, foreground_exe: Option<&str>) -> &'a str {
    if let Some(p) = cfg.pinned_profile.as_deref() {
        if cfg.profile(p).is_some() {
            return p;
        }
    }
    if let Some(exe) = foreground_exe {
        let name = file_name(exe);
        for g in &cfg.games {
            if file_name(&g.exe).eq_ignore_ascii_case(name) && cfg.profile(&g.profile).is_some() {
                return &g.profile;
            }
        }
    }
    &cfg.default_profile
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{GameBinding, Profile};

    fn cfg() -> Config {
        let p = |n: &str| Profile {
            name: n.into(),
            ..Profile::default()
        };
        Config {
            profiles: vec![p("Varsayılan"), p("Oyun"), p("Sabit")],
            games: vec![
                GameBinding {
                    exe: "cs2.exe".into(),
                    profile: "Oyun".into(),
                },
                GameBinding {
                    exe: "eski.exe".into(),
                    profile: "Yok".into(),
                },
            ],
            ..Config::default()
        }
    }

    #[test]
    fn pinned_wins() {
        let mut c = cfg();
        c.pinned_profile = Some("Sabit".into());
        assert_eq!(select(&c, Some(r"C:\Games\cs2.exe")), "Sabit");
    }

    #[test]
    fn game_match_case_insensitive() {
        assert_eq!(select(&cfg(), Some(r"C:\Games\CS2.EXE")), "Oyun");
    }

    #[test]
    fn unknown_exe_gives_default() {
        assert_eq!(select(&cfg(), Some(r"C:\x\notepad.exe")), "Varsayılan");
    }

    #[test]
    fn binding_to_missing_profile_ignored() {
        assert_eq!(select(&cfg(), Some(r"D:\eski.exe")), "Varsayılan");
    }

    #[test]
    fn none_foreground_gives_default() {
        assert_eq!(select(&cfg(), None), "Varsayılan");
    }
}
