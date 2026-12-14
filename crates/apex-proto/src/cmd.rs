//! Fare sınıfı komut sabitleri (docs/protocol.md). Özgün yazımlar korunmuştur.

pub const SET_REV: u8 = 0;
pub const GET_REV: u8 = 128;
pub const SET_WIRELESS_SYNC: u8 = 1;
pub const SET_RESERT: u8 = 2;
pub const SET_REPORT: u8 = 4;
pub const GET_REPORT: u8 = 132;
pub const SET_PROFILE: u8 = 5;
pub const GET_PROFILE: u8 = 133;
pub const SET_KBOPTION: u8 = 6;
pub const GET_KBOPTION: u8 = 134;
pub const SET_KEYMATRIX: u8 = 9;
pub const GET_KEYMATRIX: u8 = 137;
pub const SET_KEYENABLE: u8 = 10;
pub const GET_KEYENABLE: u8 = 138;
pub const SET_MACRO: u8 = 11;
pub const GET_MACRO: u8 = 139;
pub const GET_INFOR: u8 = 143;
pub const SET_FN: u8 = 16;
pub const GET_FN: u8 = 144;
pub const SET_DEBOUNCE: u8 = 17;
pub const GET_DEBOUNCE: u8 = 145;
pub const SET_SLEEPTIME: u8 = 18;
pub const GET_SLEEPTIME: u8 = 146;
pub const SET_USERGIFSTART: u8 = 24;
pub const SET_USERGIF: u8 = 25;
pub const SET_OLEDOPTION: u8 = 34;
pub const GET_OLEDOPTION: u8 = 162;
pub const SETTFTLCDDATA: u8 = 37;
pub const GETTFTLCDDATA: u8 = 165;
pub const SET_OLEDCLOCK: u8 = 40;
pub const SET_SCREEN_24BITDATA: u8 = 41;
pub const GET_SCREEN_24BITDATA: u8 = 169;
pub const SET_OLEDEFFECT: u8 = 43;
pub const GET_OLEDEFFECT: u8 = 171;
pub const SET_FLASHCHIPERASSE: u8 = 44;
pub const GET_FLASHCHIPERASSE: u8 = 172;
pub const GETOLED_VERSION: u8 = 173;
pub const SET_OLED_BOOT: u8 = 48;
pub const GET_OLED_BOOT: u8 = 176;
pub const SET_OLED_BOOTSTART: u8 = 49;
pub const GET_OLED_BOOTSTART: u8 = 177;
pub const MOUSE_SET_KEYMATRIX: u8 = 80;
pub const MOUSE_GET_KEYMATRIX: u8 = 208;
pub const MOUSE_SET_FNMATRIX: u8 = 81;
pub const MOUSE_GET_FNMATRIX: u8 = 209;
pub const MOUSE_SET_USERPIC: u8 = 82;
pub const MOUSE_GET_USERPIC: u8 = 210;
pub const MOUSE_SET_OPTIONPARAM0: u8 = 83;
pub const MOUSE_GET_OPTIONPARAM0: u8 = 211;
pub const MOUSE_SET_OPTIONPARAM1: u8 = 84;
pub const MOUSE_GET_OPTIONPARAM1: u8 = 212;
pub const SET_DOWNCOUNT: u8 = 85;
pub const SET_CONTROLRECOIL: u8 = 96;
pub const GET_CONTROLRECOIL: u8 = 224;

/// Başka ailelerden.
pub const SETTFTFLASHDATA: u8 = 50;
pub const GETTFTFLASHDATA: u8 = 178;

pub const BIG_CMD_DELAY_MS: u64 = 500;

/// Pil komutu bu sınıfta tanımsız; başka ailelerde 130 ya da 131.
pub const GET_BATTERY_CANDIDATES: [u8; 2] = [130, 131];

/// Alıcıya özgü durum sorgusu (cevap `AA 55 ..`); READ_COMMANDS'a dahil değil.
pub const DONGLE_GET_STATUS: u8 = 253;

/// Alıcının röle durumu (cevap `<hazır> 00 <pil%> ..`); sağlamasız gönderilir, READ_COMMANDS'a dahil değil.
pub const RELAY_STATUS: u8 = 0xF7;
/// Alıcının röle okuması (fareden gelen 64 baytlık cevap); sağlamasız gönderilir, READ_COMMANDS'a dahil değil.
pub const RELAY_READ: u8 = 0xFC;

/// Fareye alıcı üzerinden (röle) gönderilecek okuma komutları, artan sırada.
pub const MOUSE_READ_COMMANDS: &[(&str, u8)] = &[
    ("GET_REV", GET_REV),
    ("GET_INFOR", GET_INFOR),
    ("MOUSE_GET_KEYMATRIX", MOUSE_GET_KEYMATRIX),
    ("MOUSE_GET_FNMATRIX", MOUSE_GET_FNMATRIX),
    ("MOUSE_GET_USERPIC", MOUSE_GET_USERPIC),
    ("MOUSE_GET_OPTIONPARAM0", MOUSE_GET_OPTIONPARAM0),
    ("MOUSE_GET_OPTIONPARAM1", MOUSE_GET_OPTIONPARAM1),
    ("GET_CONTROLRECOIL", GET_CONTROLRECOIL),
];

/// Gerçek cihazda komut yankısı OLMADAN (veri bayt 0'dan) cevap veren fare komutları.
pub const MOUSE_NO_ECHO: &[u8] = &[MOUSE_GET_KEYMATRIX, MOUSE_GET_FNMATRIX];

/// Güvenle okunabilen GET komutları (yasak listedekiler ve başka ailelerin komutları hariç), artan sırada.
/// 165 (GETTFTLCDDATA) yok: ekran yüklemesini başlatır, yazma sayılır (bkz. `safety`).
pub const READ_COMMANDS: &[(&str, u8)] = &[
    ("GET_REV", GET_REV),
    ("GET_REPORT", GET_REPORT),
    ("GET_PROFILE", GET_PROFILE),
    ("GET_KBOPTION", GET_KBOPTION),
    ("GET_KEYMATRIX", GET_KEYMATRIX),
    ("GET_KEYENABLE", GET_KEYENABLE),
    ("GET_MACRO", GET_MACRO),
    ("GET_INFOR", GET_INFOR),
    ("GET_FN", GET_FN),
    ("GET_DEBOUNCE", GET_DEBOUNCE),
    ("GET_SLEEPTIME", GET_SLEEPTIME),
    ("GET_OLEDOPTION", GET_OLEDOPTION),
    ("GET_SCREEN_24BITDATA", GET_SCREEN_24BITDATA),
    ("GET_OLEDEFFECT", GET_OLEDEFFECT),
    ("GETOLED_VERSION", GETOLED_VERSION),
    ("MOUSE_GET_KEYMATRIX", MOUSE_GET_KEYMATRIX),
    ("MOUSE_GET_FNMATRIX", MOUSE_GET_FNMATRIX),
    ("MOUSE_GET_USERPIC", MOUSE_GET_USERPIC),
    ("MOUSE_GET_OPTIONPARAM0", MOUSE_GET_OPTIONPARAM0),
    ("MOUSE_GET_OPTIONPARAM1", MOUSE_GET_OPTIONPARAM1),
    ("GET_CONTROLRECOIL", GET_CONTROLRECOIL),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::safety::{check, SafetyMode};

    #[test]
    fn read_commands_all_pass_readonly() {
        for (name, c) in READ_COMMANDS {
            assert!(check(*c, SafetyMode::ReadOnly).is_ok(), "{name}");
        }
    }

    #[test]
    fn dongle_status_passes_readonly() {
        assert!(check(DONGLE_GET_STATUS, SafetyMode::ReadOnly).is_ok());
    }

    #[test]
    fn relay_and_mouse_commands_pass_readonly() {
        assert!(check(RELAY_STATUS, SafetyMode::ReadOnly).is_ok());
        assert!(check(RELAY_READ, SafetyMode::ReadOnly).is_ok());
        assert!(!READ_COMMANDS
            .iter()
            .any(|(_, c)| *c == RELAY_STATUS || *c == RELAY_READ));
        for (name, c) in MOUSE_READ_COMMANDS {
            assert!(check(*c, SafetyMode::ReadOnly).is_ok(), "{name}");
        }
        assert!(MOUSE_READ_COMMANDS.windows(2).all(|w| w[0].1 < w[1].1));
    }

    #[test]
    fn screen_prepare_is_not_a_probe_read() {
        assert!(!READ_COMMANDS.iter().any(|(_, c)| *c == GETTFTLCDDATA));
    }

    #[test]
    fn read_commands_sorted_unique() {
        assert!(READ_COMMANDS.windows(2).all(|w| w[0].1 < w[1].1));
    }
}
