//! Lecture du format source de GeneWeb (`.gw`, produit par `gwu`).
//!
//! Pris en charge :
//! - `fam Nom Prénom[.n] [infos] +[date] [#mp lieu] [#ms source] Nom Prénom[.n] [infos]`
//!   suivi de `beg` / `- h|f Prénom[.n] [Nom] [infos]` / `end` ;
//! - infos personnelles : naissance (date, `#bp` lieu, `#bs` source),
//!   baptême (`!date`, `#pp`, `#ps`), décès (date ou `0`, `#mj`, `#od`,
//!   `#dgd` ; `#dp`, `#ds`), inhumation (`#buri`/`#crem` [date], `#rp`,
//!   `#rs`), surnoms (`#nick`), accès (`#apubl`, `#apriv`) ;
//! - dates GeneWeb : `12/3/1850`, `3/1850`, `1850`, `~` (vers), `?`
//!   (peut-être), `<`, `>`, `1850..1852`, `1850|1852` (l'un ou l'autre) ;
//! - lignes de famille `src` (source du mariage), `comm` (notes), `cbp` /
//!   `csrc` (lieu et source de naissance communs aux enfants) ;
//! - blocs `notes … beg … end notes`, `pevt … end pevt` (`#birt`, `#bapt`,
//!   `#deat`, `#buri`), `fevt … end fevt` (`#marr`).
//!
//! Le reste (titres, alias, témoins, relations, pages wiki) est ignoré et
//! signalé. Dans les noms, `_` remplace l'espace.

use std::collections::HashMap;

use genealogy_types::dates::{DateQualifier, GenealogicalDate, PartialDate};
use genealogy_types::Sex;

use crate::encoding::{decode, detect, Charset};
use crate::model::{Batch, EventRec, FamilyRec, PersonRec, PlaceRec, SourceRec};

fn unescape(token: &str) -> String {
    token.replace('_', " ").trim().to_string()
}

fn parse_gw_simple(text: &str) -> Result<PartialDate, String> {
    let numbers: Vec<&str> = text.split('/').collect();
    let n = |s: &str| s.parse::<u32>().map_err(|_| format!("date non reconnue « {text} »"));
    let d = match numbers.as_slice() {
        [y] => PartialDate::new(n(y)? as i32, None, None),
        [m, y] => PartialDate::new(n(y)? as i32, Some(n(m)?).filter(|m| *m > 0), None),
        [d, m, y] => {
            let (d, m) = (n(d)?, n(m)?);
            match (d, m) {
                (0, 0) => PartialDate::new(n(y)? as i32, None, None),
                (0, m) => PartialDate::new(n(y)? as i32, Some(m), None),
                (d, m) => PartialDate::new(n(y)? as i32, Some(m), Some(d)),
            }
        }
        _ => return Err(format!("date non reconnue « {text} »")),
    };
    d.map_err(|e| e.to_string())
}

/// Date GeneWeb. `Ok((date, note))` : la note signale une nuance perdue
/// (« peut-être », « l'un ou l'autre »).
pub fn parse_gw_date(token: &str) -> Result<(GenealogicalDate, Option<String>), String> {
    let t = token.trim();
    if t.starts_with("0(") || t.starts_with('(') {
        return Err(format!("date en texte libre : « {t} »"));
    }
    if t.ends_with(['J', 'F', 'H']) {
        return Err(format!("calendrier non grégorien : « {t} »"));
    }
    let (qualifier, body, note) = match t.chars().next() {
        Some('~') => (DateQualifier::About, &t[1..], None),
        Some('?') => (DateQualifier::About, &t[1..], Some("Date incertaine (peut-être)".to_string())),
        Some('<') => (DateQualifier::Before, &t[1..], None),
        Some('>') => (DateQualifier::After, &t[1..], None),
        _ => (DateQualifier::Exact, t, None),
    };
    if let Some((a, b)) = body.split_once("..") {
        let date = GenealogicalDate::between(parse_gw_simple(a)?, parse_gw_simple(b)?).map_err(|e| e.to_string())?;
        return Ok((date, note));
    }
    if let Some((a, b)) = body.split_once('|') {
        let (a, b) = (parse_gw_simple(a)?, parse_gw_simple(b)?);
        let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
        let date = GenealogicalDate::between(lo, hi).map_err(|e| e.to_string())?;
        return Ok((date, Some(format!("Date : l'une ou l'autre ({t})"))));
    }
    let date = GenealogicalDate::new(qualifier, parse_gw_simple(body)?).map_err(|e| e.to_string())?;
    Ok((date, note))
}

/// Un jeton est-il une date (ou `0`) plutôt qu'un nom ?
fn is_date_token(t: &str) -> bool {
    let t = t.trim_start_matches(['~', '?', '<', '>']);
    t.starts_with(|c: char| c.is_ascii_digit()) || t.starts_with("0(")
}

/// Balises suivies d'un argument.
const WITH_ARG: &[&str] = &[
    "#bp", "#bs", "#pp", "#ps", "#dp", "#ds", "#rp", "#rs", "#mp", "#ms", "#occu", "#src", "#nick",
    "#alias", "#salias", "#image", "#qual", "#fn", "#ep", "#es", "#comm",
];

fn ensure(event: &mut Option<EventRec>) -> &mut EventRec {
    event.get_or_insert_with(EventRec::default)
}

fn set_date(event: &mut EventRec, token: &str, batch: &mut Batch, line: usize) {
    match parse_gw_date(token) {
        Ok((date, note)) => {
            event.date = Some(date);
            if let Some(note) = note {
                event.add_note(note);
            }
        }
        Err(reason) => {
            batch.warn(line, format!("date conservée en note ({reason})"));
            event.add_note(format!("Date d'origine : {token}"));
        }
    }
}

fn source(title: &str) -> SourceRec {
    SourceRec {
        title: unescape(title),
        ..Default::default()
    }
}

/// Informations personnelles lues dans une ligne `fam` ou d'enfant.
#[derive(Default)]
struct Info {
    birth: Option<EventRec>,
    baptism: Option<EventRec>,
    death: Option<EventRec>,
    burial: Option<EventRec>,
    nicknames: Vec<String>,
    occupation: Vec<String>,
    private: Option<bool>,
    present: bool,
}

/// Lit les informations à partir de `tokens[*i]`, jusqu'à `stop` (exclu).
fn parse_info(tokens: &[&str], i: &mut usize, stop: impl Fn(&str) -> bool, batch: &mut Batch, line: usize) -> Info {
    let mut info = Info::default();
    let mut date_slots = 0; // 0 : naissance attendue, 1 : décès attendu
    while *i < tokens.len() && !stop(tokens[*i]) {
        let tok = tokens[*i];
        *i += 1;
        info.present = true;
        let arg = |i: &mut usize| -> Option<String> {
            let v = tokens.get(*i).map(|s| unescape(s));
            *i += 1;
            v
        };
        match tok {
            "#bp" => ensure(&mut info.birth).place = arg(i).map(PlaceRec::named),
            "#bs" => ensure(&mut info.birth).sources.extend(arg(i).map(|s| source(&s))),
            "#pp" => ensure(&mut info.baptism).place = arg(i).map(PlaceRec::named),
            "#ps" => ensure(&mut info.baptism).sources.extend(arg(i).map(|s| source(&s))),
            "#dp" => ensure(&mut info.death).place = arg(i).map(PlaceRec::named),
            "#ds" => ensure(&mut info.death).sources.extend(arg(i).map(|s| source(&s))),
            "#rp" => ensure(&mut info.burial).place = arg(i).map(PlaceRec::named),
            "#rs" => ensure(&mut info.burial).sources.extend(arg(i).map(|s| source(&s))),
            "#nick" => info.nicknames.extend(arg(i)),
            "#occu" => info.occupation.extend(arg(i)),
            "#apriv" => info.private = Some(true),
            "#apubl" => info.private = Some(false),
            "#mj" | "#od" | "#dgd" => {
                ensure(&mut info.death);
                date_slots = 2;
            }
            "#buri" | "#crem" => {
                let event = ensure(&mut info.burial);
                if tok == "#crem" {
                    event.add_note("Crémation");
                }
                if tokens.get(*i).is_some_and(|t| is_date_token(t)) {
                    let d = tokens[*i];
                    *i += 1;
                    set_date(event, d, batch, line);
                }
            }
            t if t.starts_with('!') => {
                set_date(ensure(&mut info.baptism), &t[1..], batch, line);
                // Le baptême suit le créneau de naissance : la date suivante
                // est celle du décès.
                date_slots = date_slots.max(1);
            }
            t if is_date_token(t) => {
                match date_slots {
                    0 => {
                        if t != "0" {
                            set_date(ensure(&mut info.birth), t, batch, line);
                        }
                    }
                    1 => {
                        let event = ensure(&mut info.death);
                        if t != "0" {
                            set_date(event, t, batch, line);
                        }
                    }
                    _ => batch.warn(line, format!("date en trop ignorée : « {t} »")),
                }
                date_slots += 1;
            }
            t if WITH_ARG.contains(&t) => {
                let _ = arg(i);
                batch.warn(line, format!("information {t} ignorée"));
            }
            t if t.starts_with('#') => batch.warn(line, format!("indicateur {t} ignoré")),
            t if t.starts_with('[') || t.starts_with('{') || t.starts_with('(') => {
                batch.warn(line, format!("titre, alias ou nom public ignoré : « {t} »"));
            }
            t => batch.warn(line, format!("élément non reconnu ignoré : « {t} »")),
        }
    }
    info
}

struct Reader {
    batch: Batch,
    index: HashMap<String, usize>,
    families: usize,
}

impl Reader {
    fn key(surname: &str, first: &str) -> (String, String, String) {
        let (first, occ) = match first.rsplit_once('.') {
            Some((f, o)) if o.chars().all(|c| c.is_ascii_digit()) && !o.is_empty() => (f, o),
            _ => (first, "0"),
        };
        let (surname, first) = (unescape(surname), unescape(first));
        let key = format!("{}|{}|{occ}", surname.to_lowercase(), first.to_lowercase());
        (key, first, surname)
    }

    /// Personne désignée par (nom, prénom) ; créée à la première mention.
    fn person(&mut self, surname: &str, first: &str) -> usize {
        let (key, first, surname) = Self::key(surname, first);
        if let Some(&i) = self.index.get(&key) {
            return i;
        }
        let mut p = PersonRec::new(key.clone());
        p.first_name = if first == "?" { String::new() } else { first };
        p.surname = if surname == "?" { String::new() } else { surname };
        self.batch.persons.push(p);
        self.index.insert(key, self.batch.persons.len() - 1);
        self.batch.persons.len() - 1
    }

    fn apply(&mut self, index: usize, info: Info) {
        if !info.present {
            return;
        }
        let p = &mut self.batch.persons[index];
        let birth = match (info.birth, info.baptism) {
            (Some(mut b), Some(bapt)) => {
                if let Some(d) = bapt.date {
                    b.add_note(format!("Baptême : {}", d.to_french()));
                }
                Some(b)
            }
            (Some(b), None) => Some(b),
            (None, Some(mut bapt)) => {
                bapt.add_note("Baptême (date de naissance inconnue)");
                Some(bapt)
            }
            (None, None) => None,
        };
        let death = match (info.death, info.burial) {
            (Some(d), _) => Some(d),
            (None, Some(mut burial)) => {
                burial.add_note("Inhumation (date de décès inconnue)");
                Some(burial)
            }
            (None, None) => None,
        };
        if p.birth.is_none() {
            p.birth = birth;
        }
        if p.death.is_none() {
            p.death = death;
        }
        p.nicknames.extend(info.nicknames);
        if !info.occupation.is_empty() {
            p.add_note(format!("Profession : {}", info.occupation.join(", ")));
        }
        if info.private.is_some() {
            p.private = info.private;
        }
    }

    fn set_sex(&mut self, index: usize, sex: Sex) {
        if self.batch.persons[index].sex == Sex::Unknown {
            self.batch.persons[index].sex = sex;
        }
    }

    /// Événement d'une ligne `pevt` / `fevt` : `#birt 1850 #p lieu #s source`.
    fn event_line(&mut self, tokens: &[&str], line: usize) -> EventRec {
        let mut event = EventRec::default();
        let mut i = 1;
        while i < tokens.len() {
            match tokens[i] {
                "#p" => {
                    event.place = tokens.get(i + 1).map(|t| PlaceRec::named(unescape(t)));
                    i += 2;
                }
                "#s" => {
                    event.sources.extend(tokens.get(i + 1).map(|t| source(t)));
                    i += 2;
                }
                "#c" | "#n" => {
                    if let Some(t) = tokens.get(i + 1) {
                        event.add_note(unescape(t));
                    }
                    i += 2;
                }
                t if is_date_token(t) => {
                    if t != "0" {
                        set_date(&mut event, t, &mut self.batch, line);
                    }
                    i += 1;
                }
                t => {
                    self.batch.warn(line, format!("élément d'événement ignoré : « {t} »"));
                    i += 1;
                }
            }
        }
        event
    }
}

/// Lit un fichier `.gw` (octets bruts ; UTF-8 si l'en-tête `encoding:
/// utf-8` est présent ou si le texte est de l'UTF-8 valide, sinon latin-1).
pub fn read_gw(bytes: &[u8]) -> Batch {
    let header = String::from_utf8_lossy(&bytes[..bytes.len().min(200)]).to_lowercase();
    let charset = if header.contains("encoding: iso-8859-1") {
        Charset::Windows1252
    } else if header.contains("encoding: utf-8") {
        Charset::Utf8
    } else {
        detect(bytes)
    };
    let (text, lossy) = decode(bytes, charset);
    let mut r = Reader {
        batch: Batch::default(),
        index: HashMap::new(),
        families: 0,
    };
    if lossy {
        r.batch.warn(0, "caractères illisibles remplacés");
    }
    let lines: Vec<&str> = text.lines().collect();
    let mut n = 0;
    // Famille en cours (lignes src, comm, cbp, csrc, fevt, beg…end).
    let mut current: Option<usize> = None;
    let mut child_place: Option<String> = None;
    let mut child_source: Option<String> = None;

    while n < lines.len() {
        let line_no = n + 1;
        let line = lines[n].trim();
        n += 1;
        if line.is_empty() || line.starts_with("encoding:") || line == "gwplus" {
            continue;
        }
        let tokens: Vec<&str> = line.split_whitespace().collect();
        match tokens[0] {
            "fam" => {
                child_place = None;
                child_source = None;
                if tokens.len() < 3 {
                    r.batch.warn(line_no, "ligne fam incomplète ignorée");
                    current = None;
                    continue;
                }
                let father = r.person(tokens[1], tokens[2]);
                let mut i = 3;
                let info = parse_info(&tokens, &mut i, |t| t.starts_with('+'), &mut r.batch, line_no);
                r.apply(father, info);
                r.set_sex(father, Sex::Male);

                let mut marriage: Option<EventRec> = None;
                if let Some(plus) = tokens.get(i) {
                    i += 1;
                    let event = ensure(&mut marriage);
                    let date = &plus[1..];
                    if !date.is_empty() {
                        set_date(event, date, &mut r.batch, line_no);
                    }
                    // Lieu, source et indicateurs du mariage, jusqu'au nom de l'épouse.
                    while i < tokens.len() && tokens[i].starts_with('#') {
                        match tokens[i] {
                            "#mp" => {
                                event.place = tokens.get(i + 1).map(|t| PlaceRec::named(unescape(t)));
                                i += 2;
                            }
                            "#ms" => {
                                event.sources.extend(tokens.get(i + 1).map(|t| source(t)));
                                i += 2;
                            }
                            other => {
                                r.batch.warn(line_no, format!("indicateur de mariage {other} ignoré"));
                                i += if WITH_ARG.contains(&other) { 2 } else { 1 };
                            }
                        }
                    }
                }
                let mother = if i + 1 < tokens.len() {
                    let m = r.person(tokens[i], tokens[i + 1]);
                    i += 2;
                    let info = parse_info(&tokens, &mut i, |_| false, &mut r.batch, line_no);
                    r.apply(m, info);
                    r.set_sex(m, Sex::Female);
                    Some(m)
                } else {
                    r.batch.warn(line_no, "conjoint absent de la ligne fam");
                    None
                };
                r.families += 1;
                let key = format!("fam{}", r.families);
                let family = FamilyRec {
                    key,
                    father: Some(r.batch.persons[father].key.clone()),
                    mother: mother.map(|m| r.batch.persons[m].key.clone()),
                    marriage,
                    ..Default::default()
                };
                r.batch.families.push(family);
                current = Some(r.batch.families.len() - 1);
            }
            "src" | "comm" | "cbp" | "csrc" | "wit" if current.is_some() => {
                let value = unescape(&line[tokens[0].len()..]);
                let f = current.unwrap();
                match tokens[0] {
                    "src" => ensure(&mut r.batch.families[f].marriage).sources.push(SourceRec {
                        title: value,
                        ..Default::default()
                    }),
                    "comm" => {
                        let fam = &mut r.batch.families[f];
                        fam.notes = Some(match fam.notes.take() {
                            Some(n) => format!("{n}\n{value}"),
                            None => value,
                        });
                    }
                    "cbp" => child_place = Some(value),
                    "csrc" => child_source = Some(value),
                    _ => r.batch.warn(line_no, "témoin ignoré"),
                }
            }
            "fevt" if current.is_some() => {
                let f = current.unwrap();
                while n < lines.len() && lines[n].trim() != "end fevt" {
                    let ev_line = lines[n].trim();
                    let ev_no = n + 1;
                    n += 1;
                    let ev_tokens: Vec<&str> = ev_line.split_whitespace().collect();
                    match ev_tokens.first() {
                        Some(&"#marr") => {
                            let event = r.event_line(&ev_tokens, ev_no);
                            r.batch.families[f].marriage = Some(event);
                        }
                        Some(t) if t.starts_with('#') => r.batch.warn(ev_no, format!("événement familial {t} ignoré")),
                        _ => {}
                    }
                }
                n += 1;
            }
            "beg" if current.is_some() => {
                let f = current.unwrap();
                let father_surname = {
                    let fam = &r.batch.families[f];
                    let parent = fam.father.as_ref().or(fam.mother.as_ref());
                    parent
                        .and_then(|k| r.index.get(k))
                        .map(|&i| r.batch.persons[i].surname.clone())
                        .unwrap_or_default()
                };
                while n < lines.len() && lines[n].trim() != "end" {
                    let child_line = lines[n].trim();
                    let child_no = n + 1;
                    n += 1;
                    let ct: Vec<&str> = child_line.split_whitespace().collect();
                    if ct.first() != Some(&"-") {
                        if !child_line.is_empty() {
                            r.batch.warn(child_no, format!("ligne d'enfant non reconnue : « {child_line} »"));
                        }
                        continue;
                    }
                    let mut i = 1;
                    let sex = match ct.get(1) {
                        Some(&"h") => {
                            i += 1;
                            Sex::Male
                        }
                        Some(&"f") => {
                            i += 1;
                            Sex::Female
                        }
                        _ => Sex::Unknown,
                    };
                    let Some(first) = ct.get(i).copied() else {
                        r.batch.warn(child_no, "enfant sans prénom ignoré");
                        continue;
                    };
                    i += 1;
                    // Nom propre à l'enfant s'il diffère de celui du père.
                    let surname = match ct.get(i) {
                        Some(t) if !is_date_token(t) && !t.starts_with(['#', '!', '[', '{', '(']) => {
                            i += 1;
                            unescape(t)
                        }
                        _ => father_surname.replace(' ', "_"),
                    };
                    let child = r.person(&surname, first);
                    let info = parse_info(&ct, &mut i, |_| false, &mut r.batch, child_no);
                    r.apply(child, info);
                    if sex != Sex::Unknown {
                        r.set_sex(child, sex);
                    }
                    let p = &mut r.batch.persons[child];
                    if let Some(place) = &child_place {
                        let b = ensure(&mut p.birth);
                        if b.place.is_none() {
                            b.place = Some(PlaceRec::named(place.clone()));
                        }
                    }
                    if let Some(src) = &child_source {
                        let b = ensure(&mut p.birth);
                        if b.sources.is_empty() {
                            b.sources.push(SourceRec {
                                title: src.clone(),
                                ..Default::default()
                            });
                        }
                    }
                    let key = r.batch.persons[child].key.clone();
                    r.batch.families[f].children.push(key);
                }
                n += 1; // « end »
            }
            "notes" if tokens.len() >= 3 => {
                let who = r.person(tokens[1], tokens[2]);
                if lines.get(n).map(|l| l.trim()) == Some("beg") {
                    n += 1;
                }
                let mut text = Vec::new();
                while n < lines.len() && lines[n].trim() != "end notes" {
                    text.push(lines[n]);
                    n += 1;
                }
                n += 1;
                let note = text.join("\n").trim().to_string();
                if !note.is_empty() {
                    r.batch.persons[who].add_note(note);
                }
                current = None;
            }
            "pevt" if tokens.len() >= 3 => {
                let who = r.person(tokens[1], tokens[2]);
                while n < lines.len() && lines[n].trim() != "end pevt" {
                    let ev_line = lines[n].trim();
                    let ev_no = n + 1;
                    n += 1;
                    let ev_tokens: Vec<&str> = ev_line.split_whitespace().collect();
                    let event = match ev_tokens.first() {
                        Some(&("#birt" | "#bapt" | "#deat" | "#buri" | "#crem")) => r.event_line(&ev_tokens, ev_no),
                        Some(t) if t.starts_with('#') => {
                            r.batch.warn(ev_no, format!("événement personnel {t} ignoré"));
                            continue;
                        }
                        _ => continue,
                    };
                    let p = &mut r.batch.persons[who];
                    match ev_tokens[0] {
                        "#birt" => p.birth = Some(event),
                        "#bapt" if p.birth.is_none() => {
                            let mut e = event;
                            e.add_note("Baptême (date de naissance inconnue)");
                            p.birth = Some(e);
                        }
                        "#deat" => p.death = Some(event),
                        "#buri" | "#crem" if p.death.is_none() => {
                            let mut e = event;
                            e.add_note("Inhumation (date de décès inconnue)");
                            p.death = Some(e);
                        }
                        _ => {}
                    }
                }
                n += 1;
                current = None;
            }
            "rel" | "notes-db" | "page-ext" | "wizard-note" => {
                let end = format!("end {}", tokens[0]);
                let alt_end = "end";
                while n < lines.len() && lines[n].trim() != end && !(tokens[0] == "rel" && lines[n].trim() == alt_end) {
                    n += 1;
                }
                n += 1;
                r.batch.warn(line_no, format!("bloc {} ignoré", tokens[0]));
                current = None;
            }
            other => {
                r.batch.warn(line_no, format!("ligne ignorée (« {other} »)"));
            }
        }
    }
    r.batch.check_references();
    r.batch
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_geneweb() {
        let fr = |s: &str| parse_gw_date(s).unwrap().0.to_french();
        assert_eq!(fr("12/3/1850"), "12 mars 1850");
        assert_eq!(fr("3/1850"), "mars 1850");
        assert_eq!(fr("0/3/1850"), "mars 1850");
        assert_eq!(fr("1850"), "1850");
        assert_eq!(fr("~1850"), "vers 1850");
        assert_eq!(fr("<1885"), "avant 1885");
        assert_eq!(fr(">1900"), "après 1900");
        assert_eq!(fr("1920..1925"), "entre 1920 et 1925");
        let (d, note) = parse_gw_date("?1850").unwrap();
        assert_eq!((d.to_french().as_str(), note.as_deref()), ("vers 1850", Some("Date incertaine (peut-être)")));
        let (d, note) = parse_gw_date("1852|1850").unwrap();
        assert_eq!(d.to_french(), "entre 1850 et 1852");
        assert!(note.unwrap().contains("l'une ou l'autre"));
        assert!(parse_gw_date("12/3/11F").is_err());
        assert!(parse_gw_date("1/1/1600J").is_err());
        assert!(parse_gw_date("0(vers_la_Toussaint)").is_err());
        assert!(parse_gw_date("31/2/1850").is_err());
    }

    const SAMPLE: &str = "encoding: utf-8
gwplus

fam Martin Louis 12/3/1850 #bp Lyon,_Rhône #bs Registre_paroissial ~1912 #dp Villeurbanne #occu Canut +15/9/1877 #mp Lyon,_Rhône #ms Acte_n°_214 Martin Jeanne !1854 #pp Vienne,_Isère 1920..1925
src Contrat_de_mariage
comm Mariage célébré en présence des deux familles
cbp Lyon,_Rhône
beg
- h Pierre 3/6/1880 11/11/1950 #dp Lyon
- f Claire <1885
- h Jean.1 0 #mj
- f Marie Durand 1890
end

fam Martin Pierre +20/10/1903 Dubois Anne 1882 #apriv
beg
- h Hugo 14/7/1905
end

notes Martin Louis
beg
Baptisé le lendemain
en l'église Saint-Nizier.
end notes

pevt Dubois Anne
#birt 1882 #p Grenoble #s Registre
#deat 1950 #p Saint-Martin
#occu
end pevt

rel Martin Hugo
beg
- adop: Martin Louis
end
";

    #[test]
    fn lecture_complete() {
        let batch = read_gw(SAMPLE.as_bytes());
        let get = |first: &str| batch.persons.iter().find(|p| p.first_name == first).unwrap_or_else(|| panic!("{first}"));
        assert_eq!(batch.persons.len(), 8, "{:?}", batch.persons.iter().map(|p| &p.first_name).collect::<Vec<_>>());

        let louis = get("Louis");
        assert_eq!((louis.surname.as_str(), louis.sex), ("Martin", Sex::Male));
        let birth = louis.birth.as_ref().unwrap();
        assert_eq!(birth.date.unwrap().to_french(), "12 mars 1850");
        assert_eq!(birth.place.as_ref().unwrap().name, "Lyon, Rhône");
        assert_eq!(birth.sources[0].title, "Registre paroissial");
        let death = louis.death.as_ref().unwrap();
        assert_eq!((death.date.unwrap().to_french().as_str(), death.place.as_ref().unwrap().name.as_str()), ("vers 1912", "Villeurbanne"));
        let notes = louis.notes.as_deref().unwrap();
        assert!(notes.contains("Profession : Canut") && notes.contains("Saint-Nizier"), "{notes}");

        let jeanne = get("Jeanne");
        assert_eq!(jeanne.sex, Sex::Female);
        let jb = jeanne.birth.as_ref().unwrap();
        assert_eq!(jb.date.unwrap().to_french(), "1854");
        assert_eq!(jb.notes.as_deref(), Some("Baptême (date de naissance inconnue)"));
        assert_eq!(jeanne.death.as_ref().unwrap().date.unwrap().to_french(), "entre 1920 et 1925");

        let fam = &batch.families[0];
        let marriage = fam.marriage.as_ref().unwrap();
        assert_eq!(marriage.date.unwrap().to_french(), "15 septembre 1877");
        assert_eq!(marriage.place.as_ref().unwrap().name, "Lyon, Rhône");
        let titles: Vec<&str> = marriage.sources.iter().map(|s| s.title.as_str()).collect();
        assert_eq!(titles, vec!["Acte n° 214", "Contrat de mariage"]);
        assert_eq!(fam.notes.as_deref(), Some("Mariage célébré en présence des deux familles"));
        assert_eq!(fam.children.len(), 4);

        let pierre = get("Pierre");
        assert_eq!(pierre.surname, "Martin", "nom hérité du père");
        assert_eq!(pierre.birth.as_ref().unwrap().place.as_ref().unwrap().name, "Lyon, Rhône", "cbp");
        assert_eq!(pierre.death.as_ref().unwrap().date.unwrap().to_french(), "11 novembre 1950");
        assert_eq!(get("Claire").birth.as_ref().unwrap().date.unwrap().to_french(), "avant 1885");
        let jean = get("Jean");
        assert!(jean.death.is_some() && jean.death.as_ref().unwrap().date.is_none(), "mort jeune, sans date");
        assert!(jean.key.ends_with("|1"), "occurrence .1");
        assert_eq!(get("Marie").surname, "Durand", "nom propre à l'enfant");

        // Pierre est réutilisé (même clé) dans la seconde famille.
        assert_eq!(batch.families[1].father, Some(pierre.key.clone()));
        let anne = get("Anne");
        assert_eq!(anne.private, Some(true));
        assert_eq!(anne.birth.as_ref().unwrap().place.as_ref().unwrap().name, "Grenoble", "pevt");
        assert_eq!(anne.death.as_ref().unwrap().place.as_ref().unwrap().name, "Saint-Martin");
        assert_eq!(batch.families[1].children.len(), 1);

        let warnings: Vec<&str> = batch.warnings.iter().map(|w| w.message.as_str()).collect();
        assert!(warnings.iter().any(|w| w.contains("bloc rel ignoré")), "{warnings:?}");
        assert!(warnings.iter().any(|w| w.contains("#occu")), "{warnings:?}");
    }

    #[test]
    fn latin1() {
        let bytes = b"encoding: iso-8859-1\nfam Lef\xE8vre Andr\xE9 1850 + Martin Zo\xE9\n";
        let batch = read_gw(bytes);
        assert_eq!(batch.persons[0].surname, "Lefèvre");
        assert_eq!(batch.persons[0].first_name, "André");
        assert_eq!(batch.persons[1].first_name, "Zoé");
    }

    #[test]
    fn dates_non_converties_en_note() {
        let batch = read_gw("fam A B 12/3/11F + C D\n".as_bytes());
        let birth = batch.persons[0].birth.as_ref().unwrap();
        assert!(birth.date.is_none());
        assert_eq!(birth.notes.as_deref(), Some("Date d'origine : 12/3/11F"));
    }
}
