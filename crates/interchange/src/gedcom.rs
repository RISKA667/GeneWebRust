//! GEDCOM 5.5.1 : lecture et écriture.
//!
//! Lecture : individus (nom, sexe, naissance ou à défaut baptême, décès ou
//! à défaut inhumation, notes, confidentialité `RESN`), familles (époux,
//! enfants dans l'ordre, mariage), sources (`SOUR` avec `TITL`, `AUTH`,
//! `PUBL`, `REPO`, citation `PAGE`), notes partagées, lieux avec
//! coordonnées (`PLAC` > `MAP` > `LATI`/`LONG`). Les autres balises sont
//! ignorées et comptées dans les avertissements.

use std::collections::HashMap;

use genealogy_types::dates::{DateQualifier, GenealogicalDate, Granularity, PartialDate};
use genealogy_types::Sex;

use crate::encoding::{decode, detect};
use crate::model::{Batch, EventRec, FamilyRec, PersonRec, PlaceRec, SourceRec};

// ------------------------------------------------------------- Structure

#[derive(Debug, Clone)]
struct Node {
    line: usize,
    xref: Option<String>,
    tag: String,
    value: String,
    children: Vec<Node>,
}

impl Node {
    fn child(&self, tag: &str) -> Option<&Node> {
        self.children.iter().find(|c| c.tag == tag)
    }

    fn children<'a>(&'a self, tag: &'a str) -> impl Iterator<Item = &'a Node> + 'a {
        self.children.iter().filter(move |c| c.tag == tag)
    }

    fn text(&self, tag: &str) -> Option<String> {
        self.child(tag)
            .map(|c| c.value.trim().to_string())
            .filter(|v| !v.is_empty())
    }

    fn pointer(&self) -> Option<&str> {
        let v = self.value.trim();
        (v.len() > 2 && v.starts_with('@') && v.ends_with('@')).then_some(v)
    }
}

/// Découpe le texte en arbre de nœuds ; `CONC` et `CONT` sont rattachés à
/// la valeur de leur parent.
fn parse_tree(text: &str, batch: &mut Batch) -> Vec<Node> {
    let mut roots: Vec<Node> = Vec::new();
    // Pile des nœuds ouverts : (niveau, chemin d'indices depuis la racine).
    let mut stack: Vec<(usize, Vec<usize>)> = Vec::new();
    for (index, raw) in text.lines().enumerate() {
        let line_no = index + 1;
        let line = raw.trim_start_matches('\u{FEFF}').trim();
        if line.is_empty() {
            continue;
        }
        let mut parts = line.splitn(2, ' ');
        let Some(level) = parts.next().and_then(|l| l.parse::<usize>().ok()) else {
            batch.warn(line_no, format!("ligne illisible ignorée : « {line} »"));
            continue;
        };
        let rest = parts.next().unwrap_or("");
        let (xref, rest) = if rest.starts_with('@') {
            match rest.split_once(' ') {
                Some((x, r)) => (Some(x.to_string()), r),
                None => (Some(rest.to_string()), ""),
            }
        } else {
            (None, rest)
        };
        let (tag, value) = match rest.split_once(' ') {
            Some((t, v)) => (t.to_uppercase(), v.to_string()),
            None => (rest.to_uppercase(), String::new()),
        };

        while stack.last().is_some_and(|(l, _)| *l >= level) {
            stack.pop();
        }
        if (tag == "CONC" || tag == "CONT") && !stack.is_empty() {
            let path = stack.last().unwrap().1.clone();
            let parent = node_at(&mut roots, &path);
            if tag == "CONT" {
                parent.value.push('\n');
            }
            parent.value.push_str(&value);
            continue;
        }
        let node = Node {
            line: line_no,
            xref,
            tag,
            value,
            children: Vec::new(),
        };
        let path = match stack.last() {
            Some((parent_level, parent_path)) if level == parent_level + 1 => {
                let parent = node_at(&mut roots, parent_path);
                parent.children.push(node);
                let mut p = parent_path.clone();
                p.push(parent.children.len() - 1);
                p
            }
            _ => {
                if level != 0 {
                    batch.warn(line_no, format!("niveau {level} inattendu, rattaché à la racine"));
                }
                roots.push(node);
                stack.clear();
                vec![roots.len() - 1]
            }
        };
        stack.push((level, path));
    }
    roots
}

fn node_at<'a>(roots: &'a mut [Node], path: &[usize]) -> &'a mut Node {
    let mut node = &mut roots[path[0]];
    for &i in &path[1..] {
        node = &mut node.children[i];
    }
    node
}

// ----------------------------------------------------------------- Dates

const MONTHS: [&str; 12] = [
    "JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC",
];

/// Date simple GEDCOM : « 12 MAR 1850 », « MAR 1850 », « 1850 »,
/// « 1700/01 » (double datation : on retient l'année grégorienne).
fn parse_simple(text: &str) -> Result<PartialDate, String> {
    let tokens: Vec<&str> = text.split_whitespace().collect();
    let year = |t: &str| -> Result<i32, String> {
        let t = t.split('/').collect::<Vec<_>>();
        let base: i32 = t[0].parse().map_err(|_| format!("année illisible « {} »", t[0]))?;
        Ok(match t.get(1) {
            // 1700/01 → 1701
            Some(suffix) if !suffix.is_empty() => {
                let s: i32 = suffix.parse().map_err(|_| "double datation illisible".to_string())?;
                let modulo = 10i32.pow(suffix.len() as u32);
                base - base.rem_euclid(modulo) + s
            }
            _ => base,
        })
    };
    let month = |t: &str| -> Result<u32, String> {
        MONTHS
            .iter()
            .position(|m| *m == t)
            .map(|i| i as u32 + 1)
            .ok_or_else(|| format!("mois inconnu « {t} »"))
    };
    let result = match tokens.as_slice() {
        [y] => PartialDate::new(year(y)?, None, None),
        [m, y] => PartialDate::new(year(y)?, Some(month(m)?), None),
        [d, m, y] => {
            let day: u32 = d.parse().map_err(|_| format!("jour illisible « {d} »"))?;
            PartialDate::new(year(y)?, Some(month(m)?), Some(day))
        }
        _ => return Err(format!("date non reconnue « {text} »")),
    };
    result.map_err(|e| e.to_string())
}

/// Convertit une date GEDCOM. Les calendriers julien, républicain et
/// hébraïque ne sont pas convertis : la date est alors refusée (le texte
/// d'origine est conservé dans les notes par l'appelant).
pub fn parse_gedcom_date(text: &str) -> Result<GenealogicalDate, String> {
    let mut t = text.trim().to_uppercase();
    if t.is_empty() {
        return Err("date vide".into());
    }
    if let Some(rest) = t.strip_prefix("@#DGREGORIAN@") {
        t = rest.trim().to_string();
    } else if t.starts_with("@#D") {
        return Err(format!("calendrier non pris en charge : « {text} »"));
    }
    if t.starts_with('(') {
        return Err(format!("date en texte libre : « {text} »"));
    }
    if t.contains("B.C.") || t.contains("BCE") {
        return Err(format!("date avant notre ère : « {text} »"));
    }
    let words: Vec<&str> = t.split_whitespace().collect();
    let rest = |n: usize| words[n..].join(" ");
    let simple = |s: &str| parse_simple(s);
    let qualified = |q: DateQualifier, s: &str| -> Result<GenealogicalDate, String> {
        GenealogicalDate::new(q, simple(s)?).map_err(|e| e.to_string())
    };
    match words.first().copied() {
        Some("ABT" | "EST" | "CAL") => qualified(DateQualifier::About, &rest(1)),
        Some("BEF") => qualified(DateQualifier::Before, &rest(1)),
        Some("AFT") => qualified(DateQualifier::After, &rest(1)),
        Some("INT") => {
            let date = rest(1);
            let date = date.split('(').next().unwrap_or("").trim().to_string();
            qualified(DateQualifier::Exact, &date)
        }
        Some("BET") => {
            let body = rest(1);
            let (a, b) = body
                .split_once(" AND ")
                .ok_or_else(|| format!("« BET » sans « AND » : « {text} »"))?;
            GenealogicalDate::between(simple(a)?, simple(b)?).map_err(|e| e.to_string())
        }
        Some("FROM") => {
            let body = rest(1);
            match body.split_once(" TO ") {
                Some((a, b)) => GenealogicalDate::between(simple(a)?, simple(b)?).map_err(|e| e.to_string()),
                None => qualified(DateQualifier::After, &body),
            }
        }
        Some("TO") => qualified(DateQualifier::Before, &rest(1)),
        _ => qualified(DateQualifier::Exact, &t),
    }
}

fn format_simple(d: &PartialDate) -> String {
    match (d.day(), d.month()) {
        (Some(day), Some(m)) => format!("{day} {} {}", MONTHS[m as usize - 1], d.year()),
        (None, Some(m)) => format!("{} {}", MONTHS[m as usize - 1], d.year()),
        _ => d.year().to_string(),
    }
}

/// Écrit une date au format GEDCOM.
pub fn format_gedcom_date(date: &GenealogicalDate) -> String {
    let start = format_simple(&date.start());
    match date.qualifier() {
        DateQualifier::Exact => start,
        DateQualifier::About => format!("ABT {start}"),
        DateQualifier::Before => format!("BEF {start}"),
        DateQualifier::After => format!("AFT {start}"),
        DateQualifier::Between => format!(
            "BET {start} AND {}",
            date.end().map(|e| format_simple(&e)).unwrap_or_default()
        ),
    }
}

// ---------------------------------------------------------------- Lecture

/// Coordonnée GEDCOM : « N45.7578 », « W1.2363 ».
fn parse_coordinate(text: &str, positive: char, negative: char) -> Option<f64> {
    let t = text.trim().to_uppercase();
    let (sign, number) = match t.chars().next()? {
        c if c == positive => (1.0, &t[1..]),
        c if c == negative => (-1.0, &t[1..]),
        _ => (1.0, t.as_str()),
    };
    number.trim().replace(',', ".").parse::<f64>().ok().map(|v| sign * v)
}

struct Reader<'a> {
    sources: HashMap<String, &'a Node>,
    repositories: HashMap<String, String>,
    notes: HashMap<String, String>,
    ignored: HashMap<String, usize>,
}

impl<'a> Reader<'a> {
    fn note_text(&self, node: &Node) -> Option<String> {
        match node.pointer() {
            Some(ptr) => self.notes.get(ptr).cloned(),
            None => Some(node.value.trim().to_string()).filter(|v| !v.is_empty()),
        }
    }

    fn source(&self, citation: &Node) -> Option<SourceRec> {
        let page = citation.text("PAGE");
        let mut source = match citation.pointer().and_then(|p| self.sources.get(p)) {
            Some(record) => SourceRec {
                title: record
                    .text("TITL")
                    .or_else(|| record.text("ABBR"))
                    .unwrap_or_else(|| "Source sans titre".into()),
                author: record.text("AUTH"),
                publication_info: page.clone().or_else(|| record.text("PUBL")),
                repository: record.child("REPO").and_then(|r| match r.pointer() {
                    Some(p) => self.repositories.get(p).cloned(),
                    None => r.text("NAME").or_else(|| Some(r.value.trim().to_string()).filter(|v| !v.is_empty())),
                }),
                notes: record.child("NOTE").and_then(|n| self.note_text(n)),
            },
            None => {
                let title = citation.value.trim().to_string();
                if title.is_empty() {
                    return None;
                }
                SourceRec {
                    title,
                    publication_info: page,
                    ..Default::default()
                }
            }
        };
        if source.publication_info.is_none() {
            source.publication_info = citation.text("PAGE");
        }
        Some(source)
    }

    fn event(&self, node: &Node, batch: &mut Batch) -> EventRec {
        let mut event = EventRec::default();
        if let Some(date) = node.child("DATE") {
            match parse_gedcom_date(&date.value) {
                Ok(d) => event.date = Some(d),
                Err(reason) => {
                    batch.warn(date.line, format!("date conservée en note ({reason})"));
                    event.add_note(format!("Date d'origine : {}", date.value.trim()));
                }
            }
        }
        if let Some(place) = node.child("PLAC") {
            let name = place.value.trim();
            if !name.is_empty() {
                let mut rec = PlaceRec::named(name);
                if let Some(map) = place.child("MAP") {
                    let lat = map.text("LATI").and_then(|v| parse_coordinate(&v, 'N', 'S'));
                    let lon = map.text("LONG").and_then(|v| parse_coordinate(&v, 'E', 'W'));
                    match (lat, lon) {
                        (Some(lat), Some(lon)) if (-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lon) => {
                            rec.latitude = Some(lat);
                            rec.longitude = Some(lon);
                        }
                        (None, None) => {}
                        _ => batch.warn(map.line, format!("coordonnées invalides ignorées pour « {name} »")),
                    }
                }
                event.place = Some(rec);
            }
        }
        for note in node.children("NOTE") {
            if let Some(text) = self.note_text(note) {
                event.add_note(text);
            }
        }
        event.sources = node.children("SOUR").filter_map(|s| self.source(s)).collect();
        event
    }

    fn ignore(&mut self, tag: &str) {
        *self.ignored.entry(tag.to_string()).or_default() += 1;
    }
}

/// « Jean Pierre /Martin/ » → (prénoms, nom).
fn split_name(value: &str) -> (String, String) {
    let value = value.trim();
    match (value.find('/'), value.rfind('/')) {
        (Some(a), Some(b)) if b > a => {
            let given = format!("{} {}", value[..a].trim(), value[b + 1..].trim());
            (given.trim().to_string(), value[a + 1..b].trim().to_string())
        }
        _ => (value.to_string(), String::new()),
    }
}

fn is_private(node: &Node) -> Option<bool> {
    node.text("RESN").map(|r| {
        let r = r.to_lowercase();
        r.contains("privacy") || r.contains("confidential")
    })
}

/// Lit un fichier GEDCOM (octets bruts, encodage détecté).
pub fn read_gedcom(bytes: &[u8]) -> Batch {
    let mut batch = Batch::default();
    let charset = detect(bytes);
    let (text, lossy) = decode(bytes, charset);
    if lossy {
        batch.warn(0, format!("caractères illisibles remplacés (encodage {charset:?})"));
    }
    let roots = parse_tree(&text, &mut batch);

    let mut reader = Reader {
        sources: HashMap::new(),
        repositories: HashMap::new(),
        notes: HashMap::new(),
        ignored: HashMap::new(),
    };
    for node in &roots {
        if let Some(xref) = &node.xref {
            match node.tag.as_str() {
                "SOUR" => {
                    reader.sources.insert(xref.clone(), node);
                }
                "REPO" => {
                    let name = node.text("NAME").unwrap_or_else(|| xref.clone());
                    reader.repositories.insert(xref.clone(), name);
                }
                "NOTE" => {
                    reader.notes.insert(xref.clone(), node.value.trim().to_string());
                }
                _ => {}
            }
        }
    }

    for node in &roots {
        match node.tag.as_str() {
            "INDI" => {
                let Some(xref) = &node.xref else {
                    batch.warn(node.line, "individu sans identifiant ignoré");
                    continue;
                };
                let mut person = PersonRec::new(xref.clone());
                if let Some(name) = node.child("NAME") {
                    let (given, surname) = split_name(&name.value);
                    person.first_name = name.text("GIVN").unwrap_or(given);
                    person.surname = name.text("SURN").unwrap_or(surname);
                    person.surname_prefix = name.text("SPFX");
                    if let Some(prefix) = &person.surname_prefix {
                        // « de Martin » dans NAME et SPFX « de » : on retire le préfixe du nom.
                        if let Some(rest) = person.surname.strip_prefix(prefix.as_str()) {
                            person.surname = rest.trim().to_string();
                        }
                    }
                    person.nicknames.extend(name.text("NICK"));
                }
                person.sex = match node.text("SEX").as_deref() {
                    Some("M") => Sex::Male,
                    Some("F") => Sex::Female,
                    _ => Sex::Unknown,
                };
                person.birth = match (node.child("BIRT"), node.child("CHR").or_else(|| node.child("BAPM"))) {
                    (Some(b), _) => Some(reader.event(b, &mut batch)),
                    (None, Some(c)) => {
                        let mut e = reader.event(c, &mut batch);
                        e.add_note("Baptême (date de naissance inconnue)");
                        Some(e)
                    }
                    _ => None,
                };
                person.death = match (node.child("DEAT"), node.child("BURI").or_else(|| node.child("CREM"))) {
                    (Some(d), _) => Some(reader.event(d, &mut batch)),
                    (None, Some(b)) => {
                        let mut e = reader.event(b, &mut batch);
                        e.add_note(if b.tag == "CREM" { "Crémation (date de décès inconnue)" } else { "Inhumation (date de décès inconnue)" });
                        Some(e)
                    }
                    _ => None,
                };
                for note in node.children("NOTE") {
                    if let Some(text) = reader.note_text(note) {
                        person.add_note(text);
                    }
                }
                let person_sources: Vec<String> = node
                    .children("SOUR")
                    .filter_map(|s| reader.source(s))
                    .map(|s| s.title)
                    .collect();
                if !person_sources.is_empty() {
                    person.add_note(format!("Sources : {}", person_sources.join(" ; ")));
                }
                person.private = is_private(node);
                for child in &node.children {
                    if !matches!(
                        child.tag.as_str(),
                        "NAME" | "SEX" | "BIRT" | "CHR" | "BAPM" | "DEAT" | "BURI" | "CREM" | "NOTE" | "SOUR" | "RESN"
                            | "FAMS" | "FAMC" | "CHAN" | "_UID" | "RIN"
                    ) {
                        reader.ignore(&child.tag);
                    }
                }
                batch.persons.push(person);
            }
            "FAM" => {
                let Some(xref) = &node.xref else {
                    batch.warn(node.line, "famille sans identifiant ignorée");
                    continue;
                };
                let mut family = FamilyRec {
                    key: xref.clone(),
                    father: node.child("HUSB").and_then(|n| n.pointer()).map(String::from),
                    mother: node.child("WIFE").and_then(|n| n.pointer()).map(String::from),
                    children: node.children("CHIL").filter_map(|n| n.pointer()).map(String::from).collect(),
                    marriage: node.child("MARR").map(|m| reader.event(m, &mut batch)),
                    notes: None,
                    private: is_private(node),
                };
                let notes: Vec<String> = node.children("NOTE").filter_map(|n| reader.note_text(n)).collect();
                if !notes.is_empty() {
                    family.notes = Some(notes.join("\n"));
                }
                for child in &node.children {
                    if !matches!(child.tag.as_str(), "HUSB" | "WIFE" | "CHIL" | "MARR" | "NOTE" | "RESN" | "CHAN" | "_UID" | "RIN") {
                        reader.ignore(&child.tag);
                    }
                }
                batch.families.push(family);
            }
            "HEAD" | "TRLR" | "SUBM" | "SUBN" | "SOUR" | "REPO" | "NOTE" => {}
            other => reader.ignore(other),
        }
    }
    let mut ignored: Vec<(String, usize)> = reader.ignored.into_iter().collect();
    ignored.sort();
    for (tag, count) in ignored {
        batch.warn(0, format!("balise {tag} ignorée ({count} fois)"));
    }
    batch.check_references();
    batch
}

// --------------------------------------------------------------- Écriture

/// Découpe une valeur longue ou multiligne en `CONT` / `CONC`.
fn write_value(out: &mut String, level: usize, tag: &str, value: &str) {
    const MAX: usize = 200;
    let mut lines = value.split('\n');
    let first = lines.next().unwrap_or("");
    let push_chunks = |out: &mut String, lvl: usize, lead_tag: &str, text: &str| {
        let chars: Vec<char> = text.chars().collect();
        let mut chunks = chars.chunks(MAX).map(|c| c.iter().collect::<String>());
        let head = chunks.next().unwrap_or_default();
        out.push_str(&format!("{lvl} {lead_tag}{}{head}\n", if head.is_empty() { "" } else { " " }));
        for chunk in chunks {
            out.push_str(&format!("{} CONC {chunk}\n", lvl + if lead_tag == "CONT" { 0 } else { 1 }));
        }
    };
    push_chunks(out, level, tag, first);
    for line in lines {
        push_chunks(out, level + 1, "CONT", line);
    }
}

fn format_coordinate(value: f64, positive: char, negative: char) -> String {
    format!("{}{:.6}", if value < 0.0 { negative } else { positive }, value.abs())
}

/// Écrit un lot en GEDCOM 5.5.1 (UTF-8). Les identifiants sont renumérotés
/// (@I1@, @F1@, @S1@, @R1@).
pub fn write_gedcom(batch: &Batch, source_name: &str) -> String {
    let mut out = String::new();
    out.push_str("0 HEAD\n1 SOUR GeneWebRust\n");
    out.push_str(&format!("2 NAME {source_name}\n"));
    out.push_str("1 GEDC\n2 VERS 5.5.1\n2 FORM LINEAGE-LINKED\n1 CHAR UTF-8\n");

    let person_ids: HashMap<&str, String> = batch
        .persons
        .iter()
        .enumerate()
        .map(|(i, p)| (p.key.as_str(), format!("@I{}@", i + 1)))
        .collect();
    let family_ids: HashMap<&str, String> = batch
        .families
        .iter()
        .enumerate()
        .map(|(i, f)| (f.key.as_str(), format!("@F{}@", i + 1)))
        .collect();

    // Sources et dépôts mutualisés.
    let mut sources: Vec<(SourceRec, String)> = Vec::new();
    let mut repositories: Vec<(String, String)> = Vec::new();
    let source_id = |s: &SourceRec, sources: &mut Vec<(SourceRec, String)>| -> String {
        let key = SourceRec {
            publication_info: None,
            ..s.clone()
        };
        if let Some((_, id)) = sources.iter().find(|(k, _)| *k == key) {
            return id.clone();
        }
        let id = format!("@S{}@", sources.len() + 1);
        sources.push((key, id.clone()));
        id
    };

    let write_event = |out: &mut String, tag: &str, e: &EventRec, sources: &mut Vec<(SourceRec, String)>| {
        if e.date.is_none() && e.place.is_none() && e.notes.is_none() && e.sources.is_empty() {
            out.push_str(&format!("1 {tag} Y\n"));
            return;
        }
        out.push_str(&format!("1 {tag}\n"));
        if let Some(d) = &e.date {
            out.push_str(&format!("2 DATE {}\n", format_gedcom_date(d)));
        }
        if let Some(p) = &e.place {
            out.push_str(&format!("2 PLAC {}\n", p.name));
            if let (Some(lat), Some(lon)) = (p.latitude, p.longitude) {
                out.push_str(&format!(
                    "3 MAP\n4 LATI {}\n4 LONG {}\n",
                    format_coordinate(lat, 'N', 'S'),
                    format_coordinate(lon, 'E', 'W')
                ));
            }
        }
        if let Some(n) = &e.notes {
            write_value(out, 2, "NOTE", n);
        }
        for s in &e.sources {
            out.push_str(&format!("2 SOUR {}\n", source_id(s, sources)));
            if let Some(page) = &s.publication_info {
                write_value(out, 3, "PAGE", page);
            }
        }
    };

    for person in &batch.persons {
        out.push_str(&format!("0 {} INDI\n", person_ids[person.key.as_str()]));
        let surname = match &person.surname_prefix {
            Some(p) => format!("{p} {}", person.surname),
            None => person.surname.clone(),
        };
        out.push_str(&format!("1 NAME {} /{surname}/\n", person.first_name));
        if !person.first_name.is_empty() {
            out.push_str(&format!("2 GIVN {}\n", person.first_name));
        }
        if let Some(p) = &person.surname_prefix {
            out.push_str(&format!("2 SPFX {p}\n"));
        }
        if !person.surname.is_empty() {
            out.push_str(&format!("2 SURN {}\n", person.surname));
        }
        for nick in &person.nicknames {
            out.push_str(&format!("2 NICK {nick}\n"));
        }
        out.push_str(match person.sex {
            Sex::Male => "1 SEX M\n",
            Sex::Female => "1 SEX F\n",
            Sex::Unknown => "1 SEX U\n",
        });
        if let Some(b) = &person.birth {
            write_event(&mut out, "BIRT", b, &mut sources);
        }
        if let Some(d) = &person.death {
            write_event(&mut out, "DEAT", d, &mut sources);
        }
        if let Some(n) = &person.notes {
            write_value(&mut out, 1, "NOTE", n);
        }
        if person.private == Some(true) {
            out.push_str("1 RESN privacy\n");
        }
        for family in &batch.families {
            if family.father.as_deref() == Some(&person.key) || family.mother.as_deref() == Some(&person.key) {
                out.push_str(&format!("1 FAMS {}\n", family_ids[family.key.as_str()]));
            }
            if family.children.contains(&person.key) {
                out.push_str(&format!("1 FAMC {}\n", family_ids[family.key.as_str()]));
            }
        }
    }

    for family in &batch.families {
        out.push_str(&format!("0 {} FAM\n", family_ids[family.key.as_str()]));
        if let Some(f) = family.father.as_deref().and_then(|k| person_ids.get(k)) {
            out.push_str(&format!("1 HUSB {f}\n"));
        }
        if let Some(m) = family.mother.as_deref().and_then(|k| person_ids.get(k)) {
            out.push_str(&format!("1 WIFE {m}\n"));
        }
        for child in family.children.iter().filter_map(|k| person_ids.get(k.as_str())) {
            out.push_str(&format!("1 CHIL {child}\n"));
        }
        if let Some(m) = &family.marriage {
            write_event(&mut out, "MARR", m, &mut sources);
        }
        if let Some(n) = &family.notes {
            write_value(&mut out, 1, "NOTE", n);
        }
        if family.private == Some(true) {
            out.push_str("1 RESN privacy\n");
        }
    }

    for (source, id) in &sources {
        out.push_str(&format!("0 {id} SOUR\n"));
        write_value(&mut out, 1, "TITL", &source.title);
        if let Some(a) = &source.author {
            out.push_str(&format!("1 AUTH {a}\n"));
        }
        if let Some(r) = &source.repository {
            let rid = match repositories.iter().find(|(name, _)| name == r) {
                Some((_, rid)) => rid.clone(),
                None => {
                    let rid = format!("@R{}@", repositories.len() + 1);
                    repositories.push((r.clone(), rid.clone()));
                    rid
                }
            };
            out.push_str(&format!("1 REPO {rid}\n"));
        }
        if let Some(n) = &source.notes {
            write_value(&mut out, 1, "NOTE", n);
        }
    }
    for (name, rid) in &repositories {
        out.push_str(&format!("0 {rid} REPO\n1 NAME {name}\n"));
    }
    out.push_str("0 TRLR\n");
    out
}

#[allow(dead_code)]
fn granularity_of(d: &PartialDate) -> Granularity {
    d.granularity()
}

#[cfg(test)]
mod tests {
    use super::*;
    use genealogy_types::dates::parse_date;

    #[test]
    fn dates_gedcom() {
        let fr = |s: &str| parse_gedcom_date(s).unwrap().to_french();
        assert_eq!(fr("12 MAR 1850"), "12 mars 1850");
        assert_eq!(fr("MAR 1850"), "mars 1850");
        assert_eq!(fr("1850"), "1850");
        assert_eq!(fr("abt 1850"), "vers 1850");
        assert_eq!(fr("EST 1850"), "vers 1850");
        assert_eq!(fr("BEF 1900"), "avant 1900");
        assert_eq!(fr("AFT 3 JUN 1900"), "après 3 juin 1900");
        assert_eq!(fr("BET 1850 AND 1852"), "entre 1850 et 1852");
        assert_eq!(fr("FROM 1850 TO 1852"), "entre 1850 et 1852");
        assert_eq!(fr("FROM 1850"), "après 1850");
        assert_eq!(fr("TO 1852"), "avant 1852");
        assert_eq!(fr("INT 1850 (selon le curé)"), "1850");
        assert_eq!(fr("@#DGREGORIAN@ 1 JAN 1900"), "1er janvier 1900");
        assert_eq!(fr("11 FEB 1700/01"), "11 février 1701");
    }

    #[test]
    fn dates_gedcom_refusees() {
        assert!(parse_gedcom_date("@#DJULIAN@ 1 JAN 1600").is_err());
        assert!(parse_gedcom_date("@#DFRENCH R@ 12 BRUM 11").is_err());
        assert!(parse_gedcom_date("(vers la Toussaint)").is_err());
        assert!(parse_gedcom_date("31 FEB 1850").is_err());
        assert!(parse_gedcom_date("12 FOO 1850").is_err());
        assert!(parse_gedcom_date("BET 1852 AND 1850").is_err());
    }

    #[test]
    fn dates_aller_retour() {
        for s in ["12/03/1850", "03/1850", "1850", "vers 1850", "avant 1900", "après 1900", "entre 1850 et 12/03/1852"] {
            let d = parse_date(s).unwrap();
            assert_eq!(parse_gedcom_date(&format_gedcom_date(&d)).unwrap(), d, "{s}");
        }
    }

    const SAMPLE: &str = "0 HEAD
1 SOUR TEST
1 CHAR UTF-8
0 @N1@ NOTE Baptisé le lendemain
1 CONT en l'église Saint-Nizier.
0 @R1@ REPO
1 NAME Archives départementales du Rhône
0 @S1@ SOUR
1 TITL Registre paroissial
2 CONC  de Saint-Nizier
1 AUTH Curé Dupont
1 REPO @R1@
0 @I1@ INDI
1 NAME Louis /Martin/
1 SEX M
1 BIRT
2 DATE 12 MAR 1850
2 PLAC Lyon, Rhône, France
3 MAP
4 LATI N45.757814
4 LONG E4.832011
2 SOUR @S1@
3 PAGE BMS 1850, f° 12
2 NOTE @N1@
1 DEAT
2 DATE ABT 1912
1 OCCU Canut
0 @I2@ INDI
1 NAME Jeanne /Martin/
1 SEX F
1 CHR
2 DATE 1854
1 BURI
2 DATE BET 1920 AND 1925
0 @I3@ INDI
1 NAME Pierre /Martin/
1 SEX M
1 BIRT
2 DATE 3 JUN 1980
0 @I4@ INDI
1 NAME Marie /de Lacroix/
2 SPFX de
1 SEX F
1 RESN privacy
0 @F1@ FAM
1 HUSB @I1@
1 WIFE @I2@
1 CHIL @I3@
1 MARR
2 DATE 15 SEP 1877
2 PLAC Lyon, Rhône, France
2 SOUR Acte de mariage n° 214
1 DIV Y
0 TRLR
";

    #[test]
    fn lecture_complete() {
        let batch = read_gedcom(SAMPLE.as_bytes());
        assert_eq!(batch.persons.len(), 4);
        let louis = &batch.persons[0];
        assert_eq!((louis.first_name.as_str(), louis.surname.as_str(), louis.sex), ("Louis", "Martin", Sex::Male));
        let birth = louis.birth.as_ref().unwrap();
        assert_eq!(birth.date.unwrap().to_french(), "12 mars 1850");
        let place = birth.place.as_ref().unwrap();
        assert_eq!(place.name, "Lyon, Rhône, France");
        assert_eq!((place.latitude, place.longitude), (Some(45.757814), Some(4.832011)));
        assert_eq!(
            birth.sources[0],
            SourceRec {
                title: "Registre paroissial de Saint-Nizier".into(),
                author: Some("Curé Dupont".into()),
                publication_info: Some("BMS 1850, f° 12".into()),
                repository: Some("Archives départementales du Rhône".into()),
                notes: None,
            }
        );
        assert_eq!(birth.notes.as_deref(), Some("Baptisé le lendemain\nen l'église Saint-Nizier."));
        assert_eq!(louis.death.as_ref().unwrap().date.unwrap().to_french(), "vers 1912");

        let jeanne = &batch.persons[1];
        assert_eq!(jeanne.birth.as_ref().unwrap().notes.as_deref(), Some("Baptême (date de naissance inconnue)"));
        assert_eq!(jeanne.death.as_ref().unwrap().date.unwrap().to_french(), "entre 1920 et 1925");

        let marie = &batch.persons[3];
        assert_eq!((marie.surname_prefix.as_deref(), marie.surname.as_str()), (Some("de"), "Lacroix"));
        assert_eq!(marie.private, Some(true));

        let fam = &batch.families[0];
        assert_eq!((fam.father.as_deref(), fam.mother.as_deref()), (Some("@I1@"), Some("@I2@")));
        assert_eq!(fam.children, vec!["@I3@".to_string()]);
        let marriage = fam.marriage.as_ref().unwrap();
        assert_eq!(marriage.sources[0].title, "Acte de mariage n° 214");

        let warnings: Vec<&str> = batch.warnings.iter().map(|w| w.message.as_str()).collect();
        assert!(warnings.contains(&"balise OCCU ignorée (1 fois)"), "{warnings:?}");
        assert!(warnings.contains(&"balise DIV ignorée (1 fois)"), "{warnings:?}");
    }

    #[test]
    fn date_non_convertie_conservee_en_note() {
        let ged = "0 @I1@ INDI\n1 NAME A /B/\n1 BIRT\n2 DATE @#DJULIAN@ 1 JAN 1600\n";
        let batch = read_gedcom(ged.as_bytes());
        let birth = batch.persons[0].birth.as_ref().unwrap();
        assert!(birth.date.is_none());
        assert_eq!(birth.notes.as_deref(), Some("Date d'origine : @#DJULIAN@ 1 JAN 1600"));
        assert!(batch.warnings[0].message.contains("calendrier non pris en charge"));
        assert_eq!(batch.warnings[0].line, 4);
    }

    #[test]
    fn ansel_dans_un_gedcom() {
        let mut bytes = b"0 HEAD\n1 CHAR ANSEL\n0 @I1@ INDI\n1 NAME H".to_vec();
        bytes.extend_from_slice(b"\xE2el\xE1ene /Fran\xF0cois/\n0 TRLR\n");
        let batch = read_gedcom(&bytes);
        assert_eq!(batch.persons[0].first_name, "Hélène");
        assert_eq!(batch.persons[0].surname, "François");
    }

    #[test]
    fn ecriture_puis_relecture_identique() {
        let original = read_gedcom(SAMPLE.as_bytes());
        let written = write_gedcom(&original, "test");
        assert!(written.starts_with("0 HEAD\n"));
        assert!(written.contains("1 CHAR UTF-8"));
        assert!(written.contains("4 LATI N45.757814"));
        assert!(written.ends_with("0 TRLR\n"));
        let reread = read_gedcom(written.as_bytes());
        // Les identifiants sont renumérotés à l'écriture : on compare le contenu.
        let strip = |b: &Batch| -> Vec<(String, String, Option<String>, Option<String>)> {
            b.persons
                .iter()
                .map(|p| {
                    (
                        p.first_name.clone(),
                        p.surname.clone(),
                        p.birth.as_ref().and_then(|e| e.date).map(|d| d.to_french()),
                        p.death.as_ref().and_then(|e| e.date).map(|d| d.to_french()),
                    )
                })
                .collect()
        };
        assert_eq!(strip(&reread), strip(&original));
        let birth = |b: &Batch| b.persons[0].birth.clone().unwrap();
        assert_eq!(birth(&reread).place, birth(&original).place);
        assert_eq!(birth(&reread).sources, birth(&original).sources);
        assert_eq!(birth(&reread).notes, birth(&original).notes);
        assert_eq!(reread.persons[3].private, Some(true));
        assert_eq!(reread.families[0].children.len(), 1);
        assert_eq!(reread.families[0].marriage.as_ref().unwrap().sources, original.families[0].marriage.as_ref().unwrap().sources);
        // Écrire deux fois donne le même texte.
        assert_eq!(write_gedcom(&reread, "test"), written);
    }

    #[test]
    fn lignes_longues_decoupees() {
        let mut out = String::new();
        let long = "x".repeat(450);
        write_value(&mut out, 1, "NOTE", &format!("{long}\nfin"));
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines.len(), 4, "{out}");
        assert!(lines[1].starts_with("2 CONC ") && lines[3] == "2 CONT fin");
        let batch = read_gedcom(format!("0 @I1@ INDI\n1 NAME A /B/\n{out}").as_bytes());
        assert_eq!(batch.persons[0].notes.as_deref(), Some(format!("{long}\nfin").as_str()));
    }

    #[test]
    fn coordonnees() {
        assert_eq!(parse_coordinate("N45.5", 'N', 'S'), Some(45.5));
        assert_eq!(parse_coordinate("W1.25", 'E', 'W'), Some(-1.25));
        assert_eq!(parse_coordinate("2,5", 'E', 'W'), Some(2.5));
        assert_eq!(parse_coordinate("Nord", 'N', 'S'), None);
    }
}
