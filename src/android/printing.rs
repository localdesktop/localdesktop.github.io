//! Printing. Linux apps look for printers at the socket of CUPS, so that is where the app answers,
//! in IPP over HTTP. There is one printer, and it opens Android's print dialog.

use std::{
    fs::{self, File},
    io::{self, BufRead, BufReader, Read, Write},
    mem,
    os::{
        fd::IntoRawFd,
        unix::net::{UnixListener, UnixStream},
    },
    path::Path,
    sync::{Mutex, PoisonError},
    thread,
};

use android_activity::AndroidApp;

use super::{
    proot::setup::write_file,
    utils::{
        application_context::get_application_context,
        ndk::{call_java, with_activity},
    },
};
use crate::core::config::arch_fs_root;

/// How a PPD calls them, how IPP does, and how large they are in points.
const PAPERS: [(&str, &str, [u32; 2]); 8] = [
    ("A4", "iso_a4_210x297mm", [595, 842]),
    ("Letter", "na_letter_8.5x11in", [612, 792]),
    ("Legal", "na_legal_8.5x14in", [612, 1008]),
    ("Tabloid", "na_ledger_11x17in", [792, 1224]),
    ("A3", "iso_a3_297x420mm", [842, 1191]),
    ("A5", "iso_a5_148x210mm", [420, 595]),
    ("A6", "iso_a6_105x148mm", [298, 420]),
    ("B5", "jis_b5_182x257mm", [516, 729]),
];

/// What printers can't reach at the edges, in points.
const MARGIN: u32 = 12;

const PPD: &str = r#"*PPD-Adobe: "4.3"
*FormatVersion: "4.3"
*FileVersion: "1.0"
*LanguageVersion: English
*LanguageEncoding: ISOLatin1
*PCFileName: "ANDROID.PPD"
*Manufacturer: "Android"
*Product: "(Android)"
*ModelName: "Android"
*ShortNickName: "Android"
*NickName: "Android"
*PSVersion: "(3010.000) 0"
*LanguageLevel: "3"
*ColorDevice: True
*DefaultColorSpace: RGB
*cupsFilter2: "application/pdf application/pdf 0 -"
"#;

/// Some apps run one of these to print.
const LP: &str = r#"#!/bin/bash
# lp and lpr without CUPS: only the title and the files have a meaning.
real=/usr/bin/${0##*/}
[ -x "$real" ] && exec "$real" "$@"
files=() title= remove=
while [ $# -gt 0 ]; do
    case $1 in
        -[JTt]) title=$2; shift ;;
        -[JTt]*) title=${1#-?} ;;
        -r) remove=1 ;;
        # The others with a value.
        -[CHPUdinoq#]) shift ;;
        -?*) ;;
        *) files+=("$1") ;;
    esac
    shift
done
for file in "${files[@]:--}"; do
    name=${title:-${file##*/}}
    cat -- "$file" | curl -sf --unix-socket /run/cups/cups.sock -H "Title: ${name#-}" -T - http://localhost/ || {
        echo "${0##*/}: $file: only PDF can be printed" >&2
        exit 1
    }
    [ -z "$remove" ] || rm -f -- "$file"
done
"#;

const INTEGER: u8 = 0x21;
const BOOLEAN: u8 = 0x22;
const ENUM: u8 = 0x23;
const RANGE: u8 = 0x33;
const TEXT: u8 = 0x41;
const NAME: u8 = 0x42;
const KEYWORD: u8 = 0x44;
const URI: u8 = 0x45;
const CHARSET: u8 = 0x47;
const LANGUAGE: u8 = 0x48;
const MIME_TYPE: u8 = 0x49;
/// A value made of members, each a name and its value, up to the end.
const COLLECTION: u8 = 0x34;
const MEMBER: u8 = 0x4a;
const END: u8 = 0x37;

/// An attribute's type, name and value. Those without a name are more values of the one before.
type Attribute<'a> = (u8, &'a str, &'a [u8]);

const HEAD: &[Attribute] = &[
    (CHARSET, "attributes-charset", b"utf-8"),
    (LANGUAGE, "attributes-natural-language", b"en"),
];

const PRINTER: &[Attribute] = &[
    (NAME, "printer-name", b"Android"),
    (
        URI,
        "printer-uri-supported",
        b"ipp://localhost/printers/Android",
    ),
    (URI, "device-uri", b"android:/print"),
    (TEXT, "printer-info", b"Android"),
    (TEXT, "printer-make-and-model", b"Android"),
    (ENUM, "printer-state", &[0, 0, 0, 3]),
    (KEYWORD, "printer-state-reasons", b"none"),
    (BOOLEAN, "printer-is-accepting-jobs", &[1]),
    // The default one, in color.
    (ENUM, "printer-type", &0x2000c_u32.to_be_bytes()),
    (KEYWORD, "ipp-versions-supported", b"1.1"),
    (KEYWORD, "", b"2.0"),
    (MIME_TYPE, "document-format-supported", b"application/pdf"),
    // So that apps put them in the document: Android's dialog can't be told how many.
    (RANGE, "copies-supported", &[0, 0, 0, 1, 0, 0, 0, 1]),
    (KEYWORD, "print-color-mode-supported", b"color"),
    (KEYWORD, "sides-supported", b"one-sided"),
];

const JOB: &[Attribute] = &[
    (INTEGER, "job-id", &[0, 0, 0, 1]),
    (URI, "job-uri", b"ipp://localhost/jobs/1"),
    (ENUM, "job-state", &[0, 0, 0, 9]),
    (KEYWORD, "job-state-reasons", b"job-completed-successfully"),
];

/// What to print once the app is on the screen again.
static WAITING: Mutex<Vec<(File, String)>> = Mutex::new(Vec::new());

/// Open Android's print dialog for a PDF.
pub fn print(android_app: &AndroidApp, pdf: File, title: String) {
    let mut waiting = WAITING.lock().unwrap_or_else(PoisonError::into_inner);
    waiting.push((pdf, title));
    drop(waiting);
    print_waiting(android_app);
}

pub fn print_waiting(android_app: &AndroidApp) {
    // Android opens no dialog from the background.
    if android_app.native_window().is_none() {
        return;
    }
    let waiting = mem::take(&mut *WAITING.lock().unwrap_or_else(PoisonError::into_inner));
    let android_app = android_app.clone();
    thread::spawn(move || {
        for (pdf, title) in waiting {
            call_java(&android_app, "Printing", "print", |env| {
                let title = env.new_string(title)?;
                Ok(vec![pdf.into_raw_fd().into(), title.into()])
            });
        }
    });
}

/// Be the printer of the Linux apps.
pub fn start(android_app: &AndroidApp) {
    let root = Path::new(arch_fs_root());
    // Somebody who installed CUPS has printers of their own.
    if root.join("usr/bin/cupsd").exists() {
        return;
    }
    let android_app = android_app.clone();
    thread::spawn(move || {
        let paper = usual_paper(&android_app);
        write_file("etc/cups/ppd/Android.ppd", ppd(paper), 0o644);
        write_file("usr/local/bin/lp", LP, 0o755);
        write_file("usr/local/bin/lpr", LP, 0o755);
        // GTK has one that runs `lpr` too, and would choose that.
        let settings = "etc/xdg/gtk-3.0/settings.ini";
        if !root.join(settings).exists() {
            let backends = "[Settings]\ngtk-print-backends=file,cups\n";
            write_file(settings, backends, 0o644);
        }

        let folder = root.join("run/cups");
        let socket = folder.join("cups.sock");
        let _ = fs::create_dir_all(folder);
        let _ = fs::remove_file(&socket);
        let listener = match UnixListener::bind(socket) {
            Ok(listener) => listener,
            Err(error) => return log::error!("Failed to open the socket for printing: {error}"),
        };
        for client in listener.incoming().flatten() {
            let android_app = android_app.clone();
            thread::spawn(move || {
                if let Err(error) = serve(client, paper, &android_app) {
                    log::warn!("Failed to answer about printing: {error}");
                }
            });
        }
    });
}

/// What people use where the phone is from, in `PAPERS`.
fn usual_paper(android_app: &AndroidApp) -> usize {
    let width = with_activity(android_app, |env, _| {
        let signature = "()Landroid/icu/util/ULocale;";
        let locale =
            env.call_static_method("android/icu/util/ULocale", "getDefault", signature, &[])?;
        let signature = "(Landroid/icu/util/ULocale;)Landroid/icu/util/LocaleData$PaperSize;";
        let class = "android/icu/util/LocaleData";
        let paper = env.call_static_method(class, "getPaperSize", signature, &[locale.borrow()])?;
        env.call_method(paper.l()?, "getWidth", "()I", &[])?.i()
    });
    usize::from(width == Some(216))
}

fn ppd(paper: usize) -> String {
    let mut ppd = String::from(PPD);
    let usual = PAPERS[paper].0;
    for key in ["PageSize", "PageRegion"] {
        ppd += &format!("*OpenUI *{key}: PickOne\n*Default{key}: {usual}\n");
        for (name, ..) in PAPERS {
            ppd += &format!("*{key} {name}: \"\"\n");
        }
        ppd += &format!("*CloseUI: *{key}\n");
    }
    ppd += &format!("*DefaultImageableArea: {usual}\n*DefaultPaperDimension: {usual}\n");
    for (name, _, [width, height]) in PAPERS {
        let (right, top) = (width - MARGIN, height - MARGIN);
        ppd += &format!("*ImageableArea {name}: \"{MARGIN} {MARGIN} {right} {top}\"\n");
        ppd += &format!("*PaperDimension {name}: \"{width} {height}\"\n");
    }
    ppd
}

/// Answer everything that an app asks on one connection.
fn serve(client: UnixStream, paper: usize, android_app: &AndroidApp) -> io::Result<()> {
    let mut output = client.try_clone()?;
    let mut input = BufReader::new(client);
    // It may come one request before the document.
    let mut title = String::new();
    loop {
        let mut request = String::new();
        if input.read_line(&mut request)? == 0 {
            return Ok(());
        }
        let (mut left, mut chunked) = (0, false);
        loop {
            let mut header = String::new();
            input.read_line(&mut header)?;
            let Some((name, value)) = header.trim().split_once(':') else {
                break;
            };
            let value = value.trim();
            match name.to_ascii_lowercase().as_str() {
                "content-length" => left = value.parse().map_err(io::Error::other)?,
                "transfer-encoding" => chunked = value == "chunked",
                "expect" => output.write_all(b"HTTP/1.1 100 Continue\r\n\r\n")?,
                "title" => title = value.into(),
                _ => {}
            }
        }
        let mut body = Body {
            input: &mut input,
            left,
            chunked,
        };
        let answer = match request.split('/').next() {
            Some("POST ") => Some(answer(&mut body, &mut title, paper, android_app)?),
            Some("PUT ") => receive(&mut body, &mut title, android_app)?.then(Vec::new),
            _ if request.contains("/Android.ppd ") => Some(ppd(paper).into()),
            _ => None,
        };
        io::copy(&mut body, &mut io::sink())?;
        let not_found = ("404 Not Found", Vec::new());
        let (status, answer) = answer.map_or(not_found, |it| ("200 OK", it));
        let length = answer.len();
        write!(
            output,
            "HTTP/1.1 {status}\r\nContent-Type: application/ipp\r\nContent-Length: {length}\r\n\r\n"
        )?;
        output.write_all(&answer)?;
    }
}

/// What comes with a request.
struct Body<'a> {
    input: &'a mut BufReader<UnixStream>,
    left: u64,
    /// In parts, each with its length in a line before it.
    chunked: bool,
}

impl Read for Body<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.left == 0 && self.chunked {
            let mut line = String::new();
            self.input.read_line(&mut line)?;
            self.left = u64::from_str_radix(line.trim(), 16).map_err(io::Error::other)?;
            if self.left == 0 {
                self.chunked = false;
                self.input.read_line(&mut line)?;
            }
        }
        let read = self.input.take(self.left).read(buffer)?;
        if read == 0 && self.left > 0 {
            // The app ended in the middle.
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        self.left -= read as u64;
        if self.left == 0 && self.chunked {
            self.input.read_line(&mut String::new())?;
        }
        Ok(read)
    }
}

/// Answer in IPP.
fn answer(
    body: &mut Body,
    title: &mut String,
    paper: usize,
    android_app: &AndroidApp,
) -> io::Result<Vec<u8>> {
    let [major, minor, operation @ .., a, b, c, d] = read::<8>(body)?;
    loop {
        match read(body)? {
            [3] => break,
            // Another group.
            [..0x10] => continue,
            _ => {}
        }
        let (name, value) = (field(body)?, field(body)?);
        // Often that of a temporary file.
        let is_document = name == b"document-name" && title.is_empty();
        if name == b"job-name" || is_document {
            *title = String::from_utf8_lossy(&value).into_owned();
        }
    }

    let mut status = 0_u16;
    let mut answer = Vec::new();
    match u16::from_be_bytes(operation) {
        // CUPS-Get-Default, CUPS-Get-Printers and Get-Printer-Attributes
        0x4001 | 0x4002 | 0x000b => {
            answer.push(4);
            write_attributes(&mut answer, PRINTER);
            let usual = PAPERS[paper].1.as_bytes();
            write_attributes(&mut answer, &[(KEYWORD, "media-default", usual)]);
            for (index, (_, paper, _)) in PAPERS.iter().enumerate() {
                let name = if index == 0 { "media-supported" } else { "" };
                write_attributes(&mut answer, &[(KEYWORD, name, paper.as_bytes())]);
            }
            // Without this CUPS makes up large margins, and Firefox prints over its header.
            let units = |points: u32| (points * 2540 / 72).to_be_bytes();
            for (index, (_, _, size)) in PAPERS.iter().enumerate() {
                let name = if index == 0 { "media-col-database" } else { "" };
                let [width, height] = size.map(units);
                let size: [Attribute; 8] = [
                    (COLLECTION, name, b""),
                    (MEMBER, "", b"media-size"),
                    (COLLECTION, "", b""),
                    (MEMBER, "", b"x-dimension"),
                    (INTEGER, "", &width),
                    (MEMBER, "", b"y-dimension"),
                    (INTEGER, "", &height),
                    (END, "", b""),
                ];
                write_attributes(&mut answer, &size);
                for side in ["bottom", "left", "right", "top"] {
                    let name = format!("media-{side}-margin");
                    let margin = units(MARGIN);
                    let margin = [(MEMBER, "", name.as_bytes()), (INTEGER, "", &margin)];
                    write_attributes(&mut answer, &margin);
                }
                write_attributes(&mut answer, &[(END, "", b"")]);
            }
        }
        // Print-Job, Create-Job, Send-Document and Get-Job-Attributes
        operation @ (2 | 5 | 6 | 9) => {
            if matches!(operation, 2 | 6) && !receive(body, title, android_app)? {
                status = 0x040a; // It isn't a PDF.
            }
            answer.push(2);
            write_attributes(&mut answer, JOB);
        }
        // Validate-Job, Cancel-Job and Get-Jobs
        4 | 8 | 10 => {}
        _ => status = 0x0501,
    }
    let [e, f] = status.to_be_bytes();
    let mut whole = vec![major, minor, e, f, a, b, c, d, 1];
    write_attributes(&mut whole, HEAD);
    whole.append(&mut answer);
    whole.push(3);
    Ok(whole)
}

fn read<const N: usize>(body: &mut Body) -> io::Result<[u8; N]> {
    let mut bytes = [0; N];
    body.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn field(body: &mut Body) -> io::Result<Vec<u8>> {
    let mut field = vec![0; u16::from_be_bytes(read(body)?).into()];
    body.read_exact(&mut field)?;
    Ok(field)
}

fn write_attributes(answer: &mut Vec<u8>, attributes: &[Attribute]) {
    for (kind, name, value) in attributes {
        answer.push(*kind);
        for field in [name.as_bytes(), value] {
            answer.extend((field.len() as u16).to_be_bytes());
            answer.extend(field);
        }
    }
}

/// Print a document. Returns whether it is a PDF.
fn receive(body: &mut Body, title: &mut String, android_app: &AndroidApp) -> io::Result<bool> {
    let mut start = Vec::new();
    body.take(4).read_to_end(&mut start)?;
    if start != b"%PDF" {
        return Ok(false);
    }
    let name = format!("print {:?}.pdf", thread::current().id());
    let path = get_application_context().data_dir.join(name);
    let mut pdf = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(true)
        .open(&path)?;
    // It is gone once nobody has it open.
    fs::remove_file(path)?;
    io::copy(&mut start.chain(body), &mut pdf)?;
    print(android_app, pdf, mem::take(title));
    Ok(true)
}
