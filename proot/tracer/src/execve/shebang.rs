//! `#!` scripts, parsed exactly like `fs/binfmt_script.c`.

use crate::errno::{Errno, Result};

/// The kernel only looks at the first `BINPRM_BUF_SIZE` bytes of a file.
pub const BUF_SIZE: usize = 256;

/// The interpreter of a script and its optional argument.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shebang {
    pub interp: Vec<u8>,
    pub arg: Option<Vec<u8>>,
}

pub fn is_script(head: &[u8]) -> bool {
    head.starts_with(b"#!")
}

fn spacetab(c: u8) -> bool {
    c == b' ' || c == b'\t'
}

fn terminator(c: u8) -> bool {
    spacetab(c) || c == 0
}

/// Parses the `#!` line of a script whose first bytes (at most [`BUF_SIZE`]) are `head`.
/// `ENOEXEC` when there is no interpreter or its name doesn't fit in the buffer.
pub fn parse(head: &[u8]) -> Result<Shebang> {
    let mut buf = [0u8; BUF_SIZE];
    let n = head.len().min(BUF_SIZE);
    buf[..n].copy_from_slice(&head[..n]);
    let last = BUF_SIZE - 1;
    let non_spacetab =
        |from: usize, to: usize, buf: &[u8]| (from..=to).find(|&i| !spacetab(buf[i]));

    // Ranges are inclusive, like the kernel's helpers. strnchr() stops at the first NUL.
    let newline = buf
        .iter()
        .take_while(|&&c| c != 0)
        .position(|&c| c == b'\n');
    let mut end = match newline {
        Some(i) => i,
        None => {
            // No newline: if the interpreter name runs to the end of the buffer it was truncated.
            let first = non_spacetab(2, last, &buf).ok_or(Errno::ENOEXEC)?;
            if !(first..=last).any(|i| terminator(buf[i])) {
                return Err(Errno::ENOEXEC);
            }
            last
        }
    };
    while spacetab(buf[end - 1]) {
        end -= 1;
    }
    let name = non_spacetab(2, end, &buf)
        .filter(|&i| i != end)
        .ok_or(Errno::ENOEXEC)?;
    let sep = (name..=end).find(|&i| terminator(buf[i]));
    let arg = match sep {
        Some(s) if buf[s] != 0 => non_spacetab(s, end, &buf),
        _ => None,
    };
    buf[end] = 0;
    if let Some(s) = sep {
        buf[s] = 0;
    }
    Ok(Shebang {
        interp: cstr(&buf[name..]),
        arg: arg.map(|a| cstr(&buf[a..])),
    })
}

fn cstr(b: &[u8]) -> Vec<u8> {
    b.iter().take_while(|&&c| c != 0).copied().collect()
}
