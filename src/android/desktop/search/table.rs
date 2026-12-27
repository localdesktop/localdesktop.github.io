//! Dictionaries without a program: a table with a line for each entry, or a folder with pictures.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::Weak,
    thread,
};

use super::{
    extension::Extension,
    is_over, rank,
    uses::{Known, Uses},
    Block, Choice, Found, Icon, Verb, What, FEWER_ROWS, LETTERS,
};
use crate::android::desktop::apps::files::Linux;

/// The columns, unless the first line says something else.
const COLUMNS: [&str; 5] = ["name", "value", "about", "icon", "words"];
/// A large table is divided among some threads, with at least this many bytes for each.
const THREADS: usize = 4;
const PART: usize = 1 << 20;
/// After this many lines it looks whether anybody still waits, and forgets all but the best.
const STEP: usize = 4096;
/// An explanation that is longer than this doesn't fit its line.
const LONG: usize = 60;

const PICTURES: [(&str, &str); 6] = [
    ("png", "image/png"),
    ("gif", "image/gif"),
    ("jpg", "image/jpeg"),
    ("jpeg", "image/jpeg"),
    ("webp", "image/webp"),
    ("svg", "image/svg+xml"),
];

/// Going by its name.
pub fn picture_type(path: &Path) -> Option<&'static str> {
    let end = path.extension()?.to_str()?;
    let found = PICTURES.iter().find(|it| it.0.eq_ignore_ascii_case(end));
    found.map(|it| it.1)
}

/// The best entries, or `None` if it has no data or nobody waits for them anymore.
pub fn search(
    extension: &Extension,
    query: &str,
    uses: &Uses,
    most: usize,
    asked: &Weak<()>,
) -> Option<Block> {
    let known = uses.of(&extension.id);
    let path = match extension.data.as_deref()? {
        data if data.as_os_str().is_empty() => extension.path.clone(),
        data => extension.path.join(data),
    };
    let linux = Linux::new()?;
    let host = linux.content(&path);
    let all = if extension.is_ours {
        let table = include_bytes!("emoji.tsv");
        lines(table, extension, &linux, query, &known, most, asked)?
    } else if host.is_dir() {
        pictures(&path, &host, query, &known, most)
    } else {
        // Others may never end, such as pipes.
        let table = host.is_file().then(|| fs::read(host).ok()).flatten();
        if table.is_none() {
            log::warn!("Failed to read {}", path.display());
        }
        let table = table.unwrap_or_default();
        lines(&table, extension, &linux, query, &known, most, asked)?
    };
    Some(Block {
        id: extension.id.clone(),
        title: extension.name.clone(),
        best: all.first().map_or(LETTERS, |it| it.0 .0 .0),
        found: all.into_iter().map(|it| it.1).collect(),
        most: FEWER_ROWS,
        ..Block::default()
    })
}

/// Where one goes: see `Known::place`. Then the first in the file, by its part and line.
type Place = ((usize, i64), usize, usize);

/// That many of the best ones, in order.
fn first<T>(mut all: Vec<(Place, T)>, most: usize) -> Vec<(Place, T)> {
    if all.len() > most {
        all.select_nth_unstable_by_key(most, |it| it.0);
        all.truncate(most);
    }
    all.sort_unstable_by_key(|it| it.0);
    all
}

/// Those that fit in a table.
fn lines(
    table: &[u8],
    extension: &Extension,
    linux: &Linux,
    query: &str,
    known: &Known,
    most: usize,
    asked: &Weak<()>,
) -> Option<Vec<(Place, Found)>> {
    // Some editors put a mark in front.
    let mut rest = table.strip_prefix(b"\xef\xbb\xbf").unwrap_or(table);
    let line_end = |table: &[u8], from: usize| {
        let end = table.iter().skip(from).position(|it| *it == b'\n');
        end.map_or(table.len(), |it| from + it + 1)
    };
    let (first_line, others) = rest.split_at(line_end(rest, 0));
    let first_line = String::from_utf8_lossy(first_line);
    let column = |name| COLUMNS.iter().position(|it| *it == name);
    let header: Option<Vec<_>> = first_line.trim_end().split('\t').map(column).collect();
    let header = header.filter(|it| it.contains(&0));
    if header.is_some() {
        rest = others;
    }
    let columns = header.unwrap_or((0..COLUMNS.len()).collect());

    let search = |part: usize, table: &[u8]| {
        let table = String::from_utf8_lossy(table);
        let mut found = Vec::new();
        for (index, line) in table.lines().enumerate() {
            if index % STEP == 0 {
                if is_over(asked) {
                    return None;
                }
                found = first(found, most);
            }
            let mut cells = [""; COLUMNS.len()];
            for (column, cell) in columns.iter().zip(line.split('\t')) {
                cells[*column] = cell;
            }
            let [name, .., words] = cells;
            let rank = rank(name, words, query).filter(|it| *it < LETTERS && !name.is_empty());
            if let Some(rank) = rank {
                found.push(((known.place(name, query, rank), part, index), cells));
            }
        }
        let found = first(found, most).into_iter();
        let found = found.map(|(place, cells)| (place, entry(cells, extension, linux)));
        Some(found.collect::<Vec<_>>())
    };
    let size = PART.max(rest.len() / THREADS);
    let found: Option<Vec<_>> = thread::scope(|scope| {
        let mut threads = Vec::new();
        while !rest.is_empty() {
            let (part, others) = rest.split_at(line_end(rest, size));
            let (index, search) = (threads.len(), &search);
            threads.push(scope.spawn(move || search(index, part)));
            rest = others;
        }
        threads.into_iter().map(|it| it.join().ok()?).collect()
    });
    Some(first(found?.into_iter().flatten().collect(), most))
}

fn entry(cells: [&str; COLUMNS.len()], extension: &Extension, linux: &Linux) -> Found {
    let [name, value, about, icon, _] = cells.map(unescape);
    let path = match value.strip_prefix("~/") {
        Some(rest) => linux.home.join(rest),
        None => PathBuf::from(&value),
    };
    let is_path = path.is_absolute() && linux.content(&path).exists();
    let is_address = ["https://", "http://", "mailto:"];
    let is_address = is_address.iter().any(|it| value.starts_with(it));
    let copy = |name, what: &String| Choice::new(name, Verb::Copy(What::Text(what.clone())));
    let actions = if is_address {
        vec![
            Choice::new("Open", Verb::Open(value.clone())),
            copy("Copy", &value),
        ]
    } else if is_path {
        vec![
            Choice::new("Open", Verb::Open(path.to_string_lossy().into_owned())),
            Choice::new("Show in Files", Verb::Show(path)),
        ]
    } else if !value.is_empty() {
        Choice::paste(What::Text(value.clone())).into()
    } else if about.is_empty() {
        vec![copy("Copy", &name)]
    } else {
        vec![copy("Copy", &name), copy("Copy the text", &about)]
    };
    let icon = match (icon.is_empty(), Icon::from(cells[1].to_string())) {
        (false, _) => Icon::from(icon).within(&extension.path),
        (true, Icon::Text(emoji)) => Icon::Text(emoji),
        _ => extension.icon.clone(),
    };
    let is_long = about.len() > LONG || about.contains('\n');
    let is_shown = matches!(&icon, Icon::Text(it) if *it == value);
    Found {
        id: cells[0].into(),
        title: name,
        // It has no lines of its own in Markdown.
        detail: match is_long {
            true => about.replace('\n', "  \n"),
            false => String::new(),
        },
        about: if about.is_empty() && !is_shown { value } else { about },
        icon,
        actions,
        ..Found::default()
    }
}

fn unescape(cell: &str) -> String {
    cell.replace("\\n", "\n").replace("\\t", "\t")
}

fn pictures(
    folder: &Path,
    host: &Path,
    query: &str,
    known: &Known,
    most: usize,
) -> Vec<(Place, Found)> {
    let files = fs::read_dir(host).into_iter().flatten().flatten();
    let mut names: Vec<_> = files
        .map(|it| it.file_name().to_string_lossy().into_owned())
        .filter(|it| !it.starts_with('.') && picture_type(Path::new(it)).is_some())
        .collect();
    names.sort_unstable();
    let names = names.into_iter().enumerate();
    let found = names.filter_map(|(index, file)| {
        let name = file.rsplit_once('.')?.0;
        let words = name.replace(['_', '-'], " ");
        let rank = rank(&words, name, query).filter(|it| *it < LETTERS)?;
        Some(((known.place(name, query, rank), 0, index), (words, file)))
    });
    let entry = |(words, file): (String, String)| {
        let name = file.rsplit_once('.').map_or("", |it| it.0);
        let (code, path) = (format!(":{name}:"), folder.join(&file));
        Found {
            id: name.into(),
            title: words,
            icon: Icon::Picture(path.to_string_lossy().into_owned()),
            actions: vec![
                Choice::new("Paste", Verb::Paste(What::File { file: path })),
                Choice::new(format!("Copy {code}"), Verb::Copy(What::Text(code.clone()))),
            ],
            about: code,
            ..Found::default()
        }
    };
    let found = first(found.collect(), most).into_iter();
    found.map(|(place, it)| (place, entry(it))).collect()
}
