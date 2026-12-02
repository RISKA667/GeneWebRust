//! Dates généalogiques : souvent incomplètes (« mars 1850 », « 1850 ») ou
//! approximatives (« vers 1850 », « avant 1900 », « entre 1850 et 1852 »).
//!
//! Ce module est pur (aucune entrée/sortie) : analyse d'une saisie libre en
//! français, affichage en français, conversion vers/depuis le stockage SQL.
//! Les dates sont exprimées dans le calendrier grégorien.

use std::cmp::Ordering;
use std::fmt;

use chrono::{Datelike, NaiveDate};
use serde::{Deserialize, Serialize};

/// Années acceptées.
pub const MIN_YEAR: i32 = 1;
pub const MAX_YEAR: i32 = 9999;

/// Nuance portée par une date.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DateQualifier {
    Exact,
    About,
    Before,
    After,
    Between,
}

impl DateQualifier {
    pub fn as_str(self) -> &'static str {
        match self {
            DateQualifier::Exact => "exact",
            DateQualifier::About => "about",
            DateQualifier::Before => "before",
            DateQualifier::After => "after",
            DateQualifier::Between => "between",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "exact" => DateQualifier::Exact,
            "about" => DateQualifier::About,
            "before" => DateQualifier::Before,
            "after" => DateQualifier::After,
            "between" => DateQualifier::Between,
            _ => return None,
        })
    }
}

/// Précision d'une date partielle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Granularity {
    Day,
    Month,
    Year,
}

impl Granularity {
    pub fn as_str(self) -> &'static str {
        match self {
            Granularity::Day => "day",
            Granularity::Month => "month",
            Granularity::Year => "year",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "day" => Granularity::Day,
            "month" => Granularity::Month,
            "year" => Granularity::Year,
            _ => return None,
        })
    }
}

/// Date connue à l'année, au mois ou au jour près. Toujours valide : un
/// jour implique un mois, et la date existe dans le calendrier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PartialDate {
    year: i32,
    month: Option<u32>,
    day: Option<u32>,
}

impl PartialDate {
    pub fn new(year: i32, month: Option<u32>, day: Option<u32>) -> Result<Self, DateError> {
        if !(MIN_YEAR..=MAX_YEAR).contains(&year) {
            return Err(DateError::YearOutOfRange(year));
        }
        match (month, day) {
            (None, Some(_)) => return Err(DateError::Invalid),
            (Some(m), _) if !(1..=12).contains(&m) => return Err(DateError::Invalid),
            (Some(m), Some(d)) if NaiveDate::from_ymd_opt(year, m, d).is_none() => {
                return Err(DateError::Invalid)
            }
            _ => {}
        }
        Ok(Self { year, month, day })
    }

    pub fn year(&self) -> i32 {
        self.year
    }

    pub fn month(&self) -> Option<u32> {
        self.month
    }

    pub fn day(&self) -> Option<u32> {
        self.day
    }

    pub fn granularity(&self) -> Granularity {
        match (self.month, self.day) {
            (Some(_), Some(_)) => Granularity::Day,
            (Some(_), None) => Granularity::Month,
            _ => Granularity::Year,
        }
    }

    /// Premier jour de la période (forme stockée).
    pub fn first_day(&self) -> NaiveDate {
        NaiveDate::from_ymd_opt(self.year, self.month.unwrap_or(1), self.day.unwrap_or(1))
            .expect("date partielle toujours valide")
    }

    /// Reconstruit une date partielle depuis sa forme stockée.
    pub fn from_storage(date: NaiveDate, granularity: Granularity) -> Self {
        let (month, day) = match granularity {
            Granularity::Day => (Some(date.month()), Some(date.day())),
            Granularity::Month => (Some(date.month()), None),
            Granularity::Year => (None, None),
        };
        Self {
            year: date.year(),
            month,
            day,
        }
    }

    /// « 1ᵉʳ mars 1850 », « mars 1850 », « 1850 ».
    pub fn to_french(&self) -> String {
        match (self.month, self.day) {
            (Some(m), Some(1)) => format!("1er {} {}", MONTHS[m as usize - 1], self.year),
            (Some(m), Some(d)) => format!("{d} {} {}", MONTHS[m as usize - 1], self.year),
            (Some(m), None) => format!("{} {}", MONTHS[m as usize - 1], self.year),
            _ => self.year.to_string(),
        }
    }

    fn sort_key(&self) -> (i32, u32, u32) {
        (self.year, self.month.unwrap_or(0), self.day.unwrap_or(0))
    }
}

impl PartialOrd for PartialDate {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for PartialDate {
    fn cmp(&self, other: &Self) -> Ordering {
        self.sort_key().cmp(&other.sort_key())
    }
}

/// Date généalogique complète.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct GenealogicalDate {
    qualifier: DateQualifier,
    start: PartialDate,
    end: Option<PartialDate>,
}

impl GenealogicalDate {
    /// Date simple (sans intervalle).
    pub fn new(qualifier: DateQualifier, date: PartialDate) -> Result<Self, DateError> {
        if qualifier == DateQualifier::Between {
            return Err(DateError::Invalid);
        }
        Ok(Self {
            qualifier,
            start: date,
            end: None,
        })
    }

    /// Intervalle « entre … et … » : la fin doit suivre le début.
    pub fn between(start: PartialDate, end: PartialDate) -> Result<Self, DateError> {
        if end <= start {
            return Err(DateError::EmptyRange);
        }
        Ok(Self {
            qualifier: DateQualifier::Between,
            start,
            end: Some(end),
        })
    }

    pub fn qualifier(&self) -> DateQualifier {
        self.qualifier
    }

    pub fn start(&self) -> PartialDate {
        self.start
    }

    pub fn end(&self) -> Option<PartialDate> {
        self.end
    }

    /// Année représentative (pour les durées de vie « 1850 – 1912 »).
    pub fn year(&self) -> i32 {
        self.start.year
    }

    /// Forme autonome : « 12 mars 1850 », « vers 1850 », « entre 1850 et 1852 ».
    pub fn to_french(&self) -> String {
        let start = self.start.to_french();
        match self.qualifier {
            DateQualifier::Exact => start,
            DateQualifier::About => format!("vers {start}"),
            DateQualifier::Before => format!("avant {start}"),
            DateQualifier::After => format!("après {start}"),
            DateQualifier::Between => format!(
                "entre {start} et {}",
                self.end.map(|e| e.to_french()).unwrap_or_default()
            ),
        }
    }

    /// Forme à insérer dans une phrase : « né le 12 mars 1850 », « né en
    /// 1850 », « né en mars 1850 », « né vers 1850 ».
    pub fn to_french_phrase(&self) -> String {
        match (self.qualifier, self.start.granularity()) {
            (DateQualifier::Exact, Granularity::Day) => format!("le {}", self.start.to_french()),
            (DateQualifier::Exact, _) => format!("en {}", self.start.to_french()),
            _ => self.to_french(),
        }
    }

    /// Forme stockée : (qualificatif, début, précision, fin, précision de fin).
    pub fn to_storage(&self) -> StoredDate {
        StoredDate {
            qualifier: self.qualifier.as_str(),
            start: self.start.first_day(),
            granularity: self.start.granularity().as_str(),
            end: self.end.map(|e| e.first_day()),
            end_granularity: self.end.map(|e| e.granularity().as_str()),
        }
    }

    /// Relit une date stockée ; `None` si le stockage est incohérent.
    pub fn from_storage(
        qualifier: &str,
        start: NaiveDate,
        granularity: &str,
        end: Option<NaiveDate>,
        end_granularity: Option<&str>,
    ) -> Option<Self> {
        let qualifier = DateQualifier::parse(qualifier)?;
        let start = PartialDate::from_storage(start, Granularity::parse(granularity)?);
        match qualifier {
            DateQualifier::Between => {
                let end = PartialDate::from_storage(end?, Granularity::parse(end_granularity?)?);
                Self::between(start, end).ok()
            }
            _ => Self::new(qualifier, start).ok(),
        }
    }
}

impl fmt::Display for GenealogicalDate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_french())
    }
}

/// Colonnes SQL d'une date.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredDate {
    pub qualifier: &'static str,
    pub start: NaiveDate,
    pub granularity: &'static str,
    pub end: Option<NaiveDate>,
    pub end_granularity: Option<&'static str>,
}

/// Erreur d'analyse ou de validation, avec un message destiné à
/// l'utilisateur.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DateError {
    Empty,
    Unrecognized(String),
    Invalid,
    YearOutOfRange(i32),
    EmptyRange,
}

impl fmt::Display for DateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DateError::Empty => write!(f, "date vide"),
            DateError::Unrecognized(input) => write!(
                f,
                "date non reconnue : « {input} ». Exemples : 12/03/1850, mars 1850, 1850, \
                 vers 1850, avant 1900, après 1900, entre 1850 et 1852"
            ),
            DateError::Invalid => write!(f, "cette date n'existe pas dans le calendrier"),
            DateError::YearOutOfRange(year) => write!(
                f,
                "année {year} hors des limites acceptées ({MIN_YEAR} à {MAX_YEAR})"
            ),
            DateError::EmptyRange => {
                write!(f, "dans « entre … et … », la seconde date doit suivre la première")
            }
        }
    }
}

impl std::error::Error for DateError {}

const MONTHS: [&str; 12] = [
    "janvier",
    "février",
    "mars",
    "avril",
    "mai",
    "juin",
    "juillet",
    "août",
    "septembre",
    "octobre",
    "novembre",
    "décembre",
];

/// Mois écrit en toutes lettres ou abrégé, avec ou sans accent.
fn parse_month_name(word: &str) -> Option<u32> {
    let word = word.trim_end_matches('.');
    let month = match word {
        "janvier" | "janv" | "jan" => 1,
        "février" | "fevrier" | "févr" | "fevr" | "fév" | "fev" => 2,
        "mars" | "mar" => 3,
        "avril" | "avr" => 4,
        "mai" => 5,
        "juin" => 6,
        "juillet" | "juil" => 7,
        "août" | "aout" => 8,
        "septembre" | "sept" | "sep" => 9,
        "octobre" | "oct" => 10,
        "novembre" | "nov" => 11,
        "décembre" | "decembre" | "déc" | "dec" => 12,
        _ => return None,
    };
    Some(month)
}

fn parse_number(text: &str) -> Option<u32> {
    if text.is_empty() || text.len() > 4 || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

fn parse_year(text: &str) -> Option<i32> {
    parse_number(text).map(|y| y as i32)
}

/// Date simple, sans qualificatif.
fn parse_partial(text: &str) -> Result<PartialDate, DateError> {
    let unrecognized = || DateError::Unrecognized(text.to_string());
    let text = text.trim();
    let text = text
        .strip_prefix("le ")
        .or_else(|| text.strip_prefix("en "))
        .unwrap_or(text)
        .trim();

    // Formes numériques : 1850, 03/1850, 12/03/1850 (séparateurs / . -),
    // ou ISO 1850-03-12 et 1850-03.
    if text.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'/' | b'.' | b'-')) {
        let parts: Vec<&str> = text.split(['/', '.', '-']).collect();
        let numbers: Option<Vec<u32>> = parts.iter().map(|p| parse_number(p)).collect();
        let numbers = numbers.ok_or_else(unrecognized)?;
        let iso = parts.first().is_some_and(|p| p.len() == 4);
        return match (numbers.as_slice(), iso) {
            ([y], _) => PartialDate::new(*y as i32, None, None),
            ([y, m], true) => PartialDate::new(*y as i32, Some(*m), None),
            ([y, m, d], true) => PartialDate::new(*y as i32, Some(*m), Some(*d)),
            ([m, y], false) if parts[1].len() == 4 => PartialDate::new(*y as i32, Some(*m), None),
            ([d, m, y], false) if parts[2].len() == 4 => {
                PartialDate::new(*y as i32, Some(*m), Some(*d))
            }
            _ => Err(unrecognized()),
        };
    }

    // Formes en lettres : « 12 mars 1850 », « 1er mars 1850 », « mars 1850 ».
    let words: Vec<&str> = text.split_whitespace().collect();
    match words.as_slice() {
        [month, year] => {
            let month = parse_month_name(month).ok_or_else(unrecognized)?;
            let year = parse_year(year).ok_or_else(unrecognized)?;
            PartialDate::new(year, Some(month), None)
        }
        [day, month, year] => {
            let day = day
                .strip_suffix("er")
                .or_else(|| day.strip_suffix('º'))
                .unwrap_or(day);
            let day = parse_number(day).ok_or_else(unrecognized)?;
            let month = parse_month_name(month).ok_or_else(unrecognized)?;
            let year = parse_year(year).ok_or_else(unrecognized)?;
            PartialDate::new(year, Some(month), Some(day))
        }
        _ => Err(unrecognized()),
    }
}

/// Analyse une saisie libre en français.
///
/// Formes acceptées (sans tenir compte de la casse) :
/// - `1850`, `03/1850`, `12/03/1850`, `1850-03-12`, `12 mars 1850`,
///   `1er mars 1850`, `mars 1850`, précédées ou non de « le » / « en » ;
/// - `vers …`, `env. …`, `environ …`, `~…` ;
/// - `avant …`, `av. …`, `<…` ;
/// - `après …`, `apres …`, `ap. …`, `>…` ;
/// - `entre … et …`, `….. …` (deux points, à la manière de GeneWeb).
pub fn parse_date(input: &str) -> Result<GenealogicalDate, DateError> {
    let normalized = input.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
    if normalized.is_empty() {
        return Err(DateError::Empty);
    }
    let text = normalized.as_str();

    if let Some(rest) = text.strip_prefix("entre ") {
        let (a, b) = rest
            .split_once(" et ")
            .ok_or_else(|| DateError::Unrecognized(input.trim().to_string()))?;
        return GenealogicalDate::between(parse_partial(a)?, parse_partial(b)?);
    }
    if let Some((a, b)) = text.split_once("..") {
        return GenealogicalDate::between(parse_partial(a)?, parse_partial(b)?);
    }

    const PREFIXES: [(&str, DateQualifier); 13] = [
        ("vers ", DateQualifier::About),
        ("environ ", DateQualifier::About),
        ("env. ", DateQualifier::About),
        ("env ", DateQualifier::About),
        ("~", DateQualifier::About),
        ("avant ", DateQualifier::Before),
        ("av. ", DateQualifier::Before),
        ("<", DateQualifier::Before),
        ("après ", DateQualifier::After),
        ("apres ", DateQualifier::After),
        ("ap. ", DateQualifier::After),
        (">", DateQualifier::After),
        ("le ", DateQualifier::Exact),
    ];
    for (prefix, qualifier) in PREFIXES {
        if let Some(rest) = text.strip_prefix(prefix) {
            return GenealogicalDate::new(qualifier, parse_partial(rest)?);
        }
    }
    let date = parse_partial(text).map_err(|err| match err {
        DateError::Unrecognized(_) => DateError::Unrecognized(input.trim().to_string()),
        other => other,
    })?;
    GenealogicalDate::new(DateQualifier::Exact, date)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fr(input: &str) -> String {
        parse_date(input).unwrap().to_french()
    }

    #[test]
    fn formes_numeriques() {
        assert_eq!(fr("1850"), "1850");
        assert_eq!(fr("03/1850"), "mars 1850");
        assert_eq!(fr("12/03/1850"), "12 mars 1850");
        assert_eq!(fr("12.03.1850"), "12 mars 1850");
        assert_eq!(fr("12-03-1850"), "12 mars 1850");
        assert_eq!(fr("1850-03-12"), "12 mars 1850");
        assert_eq!(fr("1850-03"), "mars 1850");
        assert_eq!(fr("1/1/1900"), "1er janvier 1900");
    }

    #[test]
    fn formes_en_lettres() {
        assert_eq!(fr("12 mars 1850"), "12 mars 1850");
        assert_eq!(fr("1er Août 1914"), "1er août 1914");
        assert_eq!(fr("3 aout 1914"), "3 août 1914");
        assert_eq!(fr("Févr. 1820"), "février 1820");
        assert_eq!(fr("le 25 décembre 1800"), "25 décembre 1800");
        assert_eq!(fr("en 1789"), "1789");
        assert_eq!(fr("  sept   1792 "), "septembre 1792");
    }

    #[test]
    fn qualificatifs() {
        assert_eq!(fr("vers 1850"), "vers 1850");
        assert_eq!(fr("~1850"), "vers 1850");
        assert_eq!(fr("env. 1850"), "vers 1850");
        assert_eq!(fr("Avant 1900"), "avant 1900");
        assert_eq!(fr("<03/1900"), "avant mars 1900");
        assert_eq!(fr("après 12/03/1900"), "après 12 mars 1900");
        assert_eq!(fr(">1900"), "après 1900");
        assert_eq!(fr("entre 1850 et 1852"), "entre 1850 et 1852");
        assert_eq!(fr("1850..mars 1852"), "entre 1850 et mars 1852");
    }

    #[test]
    fn forme_de_phrase() {
        let phrase = |s: &str| parse_date(s).unwrap().to_french_phrase();
        assert_eq!(phrase("12/03/1850"), "le 12 mars 1850");
        assert_eq!(phrase("03/1850"), "en mars 1850");
        assert_eq!(phrase("1850"), "en 1850");
        assert_eq!(phrase("vers 1850"), "vers 1850");
        assert_eq!(phrase("entre 1850 et 1852"), "entre 1850 et 1852");
    }

    #[test]
    fn erreurs() {
        assert_eq!(parse_date("   "), Err(DateError::Empty));
        assert!(matches!(parse_date("hier"), Err(DateError::Unrecognized(_))));
        assert!(matches!(parse_date("12 brumaire 1850"), Err(DateError::Unrecognized(_))));
        assert_eq!(parse_date("31/02/1850"), Err(DateError::Invalid));
        assert_eq!(parse_date("13/1850"), Err(DateError::Invalid));
        assert_eq!(parse_date("0"), Err(DateError::YearOutOfRange(0)));
        assert_eq!(parse_date("entre 1852 et 1850"), Err(DateError::EmptyRange));
        assert_eq!(parse_date("entre 1850 et 1850"), Err(DateError::EmptyRange));
        assert!(matches!(parse_date("entre 1850"), Err(DateError::Unrecognized(_))));
        assert!(matches!(parse_date("12/3/85"), Err(DateError::Unrecognized(_))));
        // Le message d'erreur reprend la saisie d'origine et donne des exemples.
        let message = parse_date("Hier soir").unwrap_err().to_string();
        assert!(message.contains("« Hier soir »") && message.contains("vers 1850"), "{message}");
    }

    #[test]
    fn annees_bissextiles() {
        assert!(parse_date("29/02/1600").is_ok());
        assert_eq!(parse_date("29/02/1900"), Err(DateError::Invalid));
    }

    #[test]
    fn aller_retour_par_le_stockage() {
        for input in [
            "12/03/1850",
            "03/1850",
            "1850",
            "vers 1850",
            "avant mars 1900",
            "après 1er janvier 1900",
            "entre 1850 et 12/03/1852",
        ] {
            let date = parse_date(input).unwrap();
            let s = date.to_storage();
            let back = GenealogicalDate::from_storage(
                s.qualifier,
                s.start,
                s.granularity,
                s.end,
                s.end_granularity,
            )
            .unwrap();
            assert_eq!(back, date, "{input}");
        }
    }

    #[test]
    fn stockage_incoherent_ignore() {
        let d = NaiveDate::from_ymd_opt(1850, 1, 1).unwrap();
        assert!(GenealogicalDate::from_storage("inconnu", d, "year", None, None).is_none());
        assert!(GenealogicalDate::from_storage("between", d, "year", None, None).is_none());
        assert!(GenealogicalDate::from_storage("exact", d, "siècle", None, None).is_none());
    }

    #[test]
    fn ordre_chronologique() {
        let a = parse_date("1850").unwrap().start();
        let b = parse_date("03/1850").unwrap().start();
        let c = parse_date("12/03/1850").unwrap().start();
        assert!(a < b && b < c);
    }
}
