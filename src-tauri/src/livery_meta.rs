//! (v4.23.0) SMART extraction of airline and registration from the
//! livery's metadata.
//!
//! Problem (reported by the user with the FBW A320 "LATAM PR-XBD"):
//! livery creators fill `atc.cfg` with random values —
//! `ATC AIRLINE` often carries the DEVELOPER's name ("Fly By Wire",
//! "Fenix") and `ATC ID` garbage ("'", "ASOBO-AI"). However, the livery's
//! TITLE almost always contains the real airline and registration:
//! "Airbus A320 Neo (FBW) LATAM PR-XBD - Combustível do Futuro".
//!
//! Strategy:
//!   · `smart_registration`: validates the ATC ID against real
//!     registration formats (XX-YYY, N-numbers, etc.); if it is garbage,
//!     it extracts it from the TITLE by regex.
//!   · `smart_airline`: discards known developer names
//!     and, in that case, looks for a real airline in the TITLE against a
//!     curated dictionary (~90 airlines).

use once_cell::sync::Lazy;
use regex::Regex;

/// Brands/developers that are NOT airlines — if `ATC AIRLINE`
/// matches one of these, the value is considered a placeholder.
const DEV_BRANDS: &[&str] = &[
    "FLYBYWIRE", "FLY BY WIRE", "FBW", "FENIX", "PMDG", "ASOBO",
    "MICROSOFT", "INIBUILDS", "INI BUILDS", "AEROSOFT", "HEADWIND",
    "HORIZON SIM", "HORIZONSIM", "LATINVFR", "CAPTAIN SIM", "JUSTFLIGHT",
    "JUST FLIGHT", "LEONARDO", "FELIS", "CARENADO", "MILVIZ", "BREDOK3D",
    "WORKING TITLE", "SALTY", "SYNAPTIC", "DIGITAL FLIGHT DYNAMICS",
    "LVFR", "BLACKSQUARE", "BLACK SQUARE",
];

/// Airline dictionary: (UPPERCASE keyword to search in the
/// title, display name). Distinctive keywords — multi-word or
/// unmistakable brands — to avoid false positives.
const AIRLINES: &[(&str, &str)] = &[
    ("LATAM", "LATAM"),
    ("CITILINK", "Citilink"),
    ("GARUDA", "Garuda Indonesia"),
    ("LION AIR", "Lion Air"),
    ("BATIK", "Batik Air"),
    ("SRIWIJAYA", "Sriwijaya Air"),
    ("AMERICAN AIRLINES", "American Airlines"),
    ("DELTA", "Delta Air Lines"),
    ("UNITED", "United Airlines"),
    ("SOUTHWEST", "Southwest Airlines"),
    ("ALASKA", "Alaska Airlines"),
    ("JETBLUE", "JetBlue"),
    ("SPIRIT", "Spirit Airlines"),
    ("FRONTIER", "Frontier Airlines"),
    ("HAWAIIAN", "Hawaiian Airlines"),
    ("ALLEGIANT", "Allegiant Air"),
    ("SUN COUNTRY", "Sun Country"),
    ("AIR CANADA", "Air Canada"),
    ("WESTJET", "WestJet"),
    ("AEROMEXICO", "Aeroméxico"),
    ("AEROMÉXICO", "Aeroméxico"),
    ("VOLARIS", "Volaris"),
    ("VIVA AEROBUS", "Viva Aerobus"),
    ("VIVAAEROBUS", "Viva Aerobus"),
    ("COPA", "Copa Airlines"),
    ("AVIANCA", "Avianca"),
    ("ARAJET", "Arajet"),
    ("CARIBBEAN AIRLINES", "Caribbean Airlines"),
    ("LIAT", "LIAT"),
    ("GOL", "GOL Linhas Aéreas"),
    ("AZUL", "Azul"),
    ("AEROLINEAS ARGENTINAS", "Aerolíneas Argentinas"),
    ("AEROLÍNEAS ARGENTINAS", "Aerolíneas Argentinas"),
    ("SKY AIRLINE", "SKY Airline"),
    ("JETSMART", "JetSMART"),
    ("BOLIVIANA", "Boliviana de Aviación"),
    ("IBERIA", "Iberia"),
    ("VUELING", "Vueling"),
    ("AIR EUROPA", "Air Europa"),
    ("RYANAIR", "Ryanair"),
    ("EASYJET", "easyJet"),
    ("BRITISH AIRWAYS", "British Airways"),
    ("VIRGIN ATLANTIC", "Virgin Atlantic"),
    ("LUFTHANSA", "Lufthansa"),
    ("CONDOR", "Condor"),
    ("EUROWINGS", "Eurowings"),
    ("AIR FRANCE", "Air France"),
    ("TRANSAVIA", "Transavia"),
    ("KLM", "KLM"),
    ("TAP ", "TAP Air Portugal"),
    ("TAP AIR", "TAP Air Portugal"),
    ("SWISS", "SWISS"),
    ("AUSTRIAN", "Austrian Airlines"),
    ("BRUSSELS AIRLINES", "Brussels Airlines"),
    ("ITA AIRWAYS", "ITA Airways"),
    ("ALITALIA", "Alitalia"),
    ("WIZZ", "Wizz Air"),
    ("TURKISH", "Turkish Airlines"),
    ("PEGASUS", "Pegasus"),
    ("AEGEAN", "Aegean Airlines"),
    ("LOT ", "LOT Polish Airlines"),
    ("FINNAIR", "Finnair"),
    ("NORWEGIAN", "Norwegian"),
    ("ICELANDAIR", "Icelandair"),
    ("AER LINGUS", "Aer Lingus"),
    ("SAS ", "SAS"),
    ("SCANDINAVIAN", "SAS"),
    ("EMIRATES", "Emirates"),
    ("QATAR", "Qatar Airways"),
    ("ETIHAD", "Etihad"),
    ("SAUDIA", "Saudia"),
    ("FLYDUBAI", "flydubai"),
    ("EL AL", "El Al"),
    ("ROYAL JORDANIAN", "Royal Jordanian"),
    ("QANTAS", "Qantas"),
    ("JETSTAR", "Jetstar"),
    ("AIR NEW ZEALAND", "Air New Zealand"),
    ("ANA ", "ANA"),
    ("ALL NIPPON", "ANA"),
    ("JAPAN AIRLINES", "Japan Airlines"),
    ("KOREAN AIR", "Korean Air"),
    ("ASIANA", "Asiana"),
    ("CHINA SOUTHERN", "China Southern"),
    ("CHINA EASTERN", "China Eastern"),
    ("AIR CHINA", "Air China"),
    ("CATHAY", "Cathay Pacific"),
    ("EVA AIR", "EVA Air"),
    ("SINGAPORE AIRLINES", "Singapore Airlines"),
    ("MALAYSIA AIRLINES", "Malaysia Airlines"),
    ("AIRASIA", "AirAsia"),
    ("VIETNAM AIRLINES", "Vietnam Airlines"),
    ("VIETJET", "VietJet"),
    ("CEBU PACIFIC", "Cebu Pacific"),
    ("PHILIPPINE AIRLINES", "Philippine Airlines"),
    ("THAI AIRWAYS", "Thai Airways"),
    ("INDIGO", "IndiGo"),
    ("AIR INDIA", "Air India"),
    ("VISTARA", "Vistara"),
    ("ETHIOPIAN", "Ethiopian Airlines"),
    ("KENYA AIRWAYS", "Kenya Airways"),
    ("EGYPTAIR", "EGYPTAIR"),
    ("ROYAL AIR MAROC", "Royal Air Maroc"),
    ("SOUTH AFRICAN", "South African Airways"),
    ("TUI", "TUI"),
];

/// Registration regex: `PR-XBD`, `PK-GQN`, `D-AIZA`, `CC-BAW`,
/// `HK-5123`, `N123AB`, `N45DX`… Group 1 = the registration.
static REG_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"\b([A-Z]{1,2}-[A-Z0-9]{2,5}|N[0-9]{1,5}[A-Z]{0,2})\b").unwrap()
});

fn is_dev_brand(s: &str) -> bool {
    let up = s.trim().to_uppercase();
    DEV_BRANDS.iter().any(|b| up == *b || up.contains(b))
}

/// Does the string look like a real registration?
fn looks_like_registration(s: &str) -> bool {
    let t = s.trim();
    // FULL match against the pattern (not a substring).
    REG_RE
        .find(t)
        .map(|m| m.start() == 0 && m.end() == t.len())
        .unwrap_or(false)
}

/// Final registration: the ATC ID if valid; if it is garbage, the first
/// recognizable registration within the TITLE; if there is none, None.
pub fn smart_registration(
    raw_reg: Option<&str>,
    title: Option<&str>,
) -> Option<String> {
    if let Some(r) = raw_reg {
        let t = r.trim().trim_matches(['\'', '"', '`']).trim();
        if looks_like_registration(&t.to_uppercase()) {
            return Some(t.to_uppercase());
        }
    }
    let title = title?;
    REG_RE
        .find(&title.to_uppercase())
        .map(|m| m.as_str().to_string())
}

/// Final airline: the ATC AIRLINE if it is NOT a known developer and
/// has content; if it is a placeholder, the first airline from the
/// dictionary that appears in the TITLE; otherwise, the original raw value (better
/// something than nothing).
pub fn smart_airline(
    raw_airline: Option<&str>,
    title: Option<&str>,
) -> Option<String> {
    let raw = raw_airline.map(|s| s.trim()).filter(|s| s.len() > 1);
    let raw_is_dev = raw.map(is_dev_brand).unwrap_or(true);
    if let (Some(r), false) = (raw, raw_is_dev) {
        return Some(r.to_string());
    }
    if let Some(t) = title {
        let up = t.to_uppercase();
        for (kw, display) in AIRLINES {
            if up.contains(kw) {
                return Some((*display).to_string());
            }
        }
    }
    raw.map(|s| s.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fbw_latam_title() {
        let title = Some("Airbus A320 Neo (FBW) LATAM PR-XBD - Combustível do Futuro");
        assert_eq!(
            smart_airline(Some("Fly By Wire"), title).as_deref(),
            Some("LATAM")
        );
        assert_eq!(
            smart_registration(Some("'"), title).as_deref(),
            Some("PR-XBD")
        );
    }

    #[test]
    fn valid_raw_passthrough() {
        assert_eq!(
            smart_registration(Some("PK-GQN"), None).as_deref(),
            Some("PK-GQN")
        );
        assert_eq!(
            smart_airline(Some("Citilink"), None).as_deref(),
            Some("Citilink")
        );
    }

    #[test]
    fn n_number() {
        let title = Some("Boeing 737-800 United N37267");
        assert_eq!(
            smart_registration(Some(""), title).as_deref(),
            Some("N37267")
        );
    }
}


/// (05/12) MSFS 2024 sends some ATC types as a localization key,
/// `ATCCOM.ATC_NAME <MAKER>.<n>.text` (optionally after `TT:`): the maker in
/// readable form ("Boeing"). Anything else is returned as it came.
pub fn readable_atc_type(raw: &str) -> String {
    let t = raw.trim();
    let upper = t.to_ascii_uppercase();
    if let Some(pos) = upper.find("ATC_NAME") {
        let rest = t[pos + "ATC_NAME".len()..].trim_start_matches([' ', '_', '.']);
        let lower = rest.to_ascii_lowercase();
        if let Some(end) = lower.strip_suffix(".text").map(|s| s.len()) {
            let body = &rest[..end];
            // Drop the ".<n>" index before ".text".
            let name = match body.rsplit_once('.') {
                Some((n, idx)) if idx.chars().all(|c| c.is_ascii_digit()) => n,
                _ => body,
            };
            let words: Vec<String> = name
                .split(['.', '_', ' '])
                .filter(|w| !w.is_empty())
                .map(|w| {
                    let mut c = w.chars();
                    match c.next() {
                        Some(f) => f.to_uppercase().collect::<String>() + &c.as_str().to_lowercase(),
                        None => String::new(),
                    }
                })
                .collect();
            if !words.is_empty() {
                return words.join(" ");
            }
        }
    }
    t.to_string()
}

#[cfg(test)]
mod readable_atc_type_tests {
    use super::readable_atc_type;

    #[test]
    fn msfs_2024_keys_become_the_maker() {
        assert_eq!(readable_atc_type("ATCCOM.ATC_NAME BOEING.0.text"), "Boeing");
        assert_eq!(readable_atc_type("TT:ATCCOM.ATC_NAME AIRBUS.0.text"), "Airbus");
        assert_eq!(readable_atc_type("ATCCOM.ATC_NAME DE_HAVILLAND.0.text"), "De Havilland");
        assert_eq!(readable_atc_type("Boeing"), "Boeing");
        assert_eq!(readable_atc_type("TT:ATCCOM.AC_MODEL_A20N.0.text"), "TT:ATCCOM.AC_MODEL_A20N.0.text");
    }
}
