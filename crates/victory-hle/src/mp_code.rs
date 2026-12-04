//! `VICTORY_MP_CODEPROBE` (off by default): read-only questions about the
//! game's own code, asked of the running process, for the multiplayer mod
//! (step C, a remote character: which of the game's functions make a ped).
//!
//! Nothing is changed and nothing is called. The image is read in place
//! (`ReadProcessMemory` on our own process), decoded with `iced-x86`, and
//! what comes back to the log is *findings*: addresses (image offsets, as the
//! rest of the repo writes them: `+0x7920b0`), which functions refer to which,
//! a function's calls and constants, and, only when asked for, a short
//! listing (at most [`DIS_MAX`] instructions). No code is saved to a file and
//! none belongs in the repo.
//!
//! Questions are lines of a text file (`VICTORY_MP_CODEPROBE=1`: `codeprobe.txt`
//! in the layer's folder `%LOCALAPPDATA%\revictory`; or the path given), read
//! again whenever the file changes, so a running game can be asked more
//! without a restart:
//!
//! ```text
//! xref 0xab56e38 0x7920b0   who reads, writes, takes the address of, calls or jumps to these
//! fn 0x7920b0               one function (its .pdata range): size, calls, data, constants
//! dis 0x7920b0 40           up to 40 instructions from there
//! strings Ped               ASCII strings of the image that contain the text
//! rtti Ped                  C++ class names (RTTI) that contain it
//! vtof 0xab56e38           the object the pointer in that global points to: its first word
//!                           is its class's vtable; who in the code takes that table's address
//!                           (its constructors, mainly), as `xref` of it
//! peek 0xab56e38 0 64       up to 256 bytes of the object that pointer points to (+offset), as words
//! bytes 0xdc3fb0 0x5f30e0  the first 48 bytes of each function as hex (the patterns the cheats
//!                           compare before calling a function of the game's)
//! slots 0xabb6918 6 64     a pool's first live slots (those whose first word is a pointer into
//!                           the image: an object with a vtable): up to 6 slots, 64 bytes each
//! poolof 0xab56e38 [init]   which object pool holds the thing the pointer in that global points
//!                           to: every function that calls the pool initialiser (default
//!                           +0x16cbe00) is looked at for the globals it writes, and the pools
//!                           those hold are searched for storage that contains the pointer
//! ```
//!
//! Addresses are image offsets (hex). A function is a `.pdata` entry (the
//! unwind table every x64 image has), so `xref` says which function each
//! reference is in.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use iced_x86::{Decoder, DecoderOptions, FlowControl, Formatter, Instruction, IntelFormatter, Mnemonic, OpKind};

/// The most instructions a `dis` lists.
const DIS_MAX: usize = 64;
/// The most lines a whole run of questions logs.
const LINES_MAX: usize = 4000;
/// The most hits of one kind of question logged.
const HITS_MAX: usize = 150;
/// The largest function `fn` reads.
const FN_MAX: usize = 0x2_0000;
const CHUNK: usize = 4 << 20;

/// A section of the image.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Section {
    rva: u32,
    size: u32,
    exec: bool,
}

/// The sections, and where the `.pdata` table is, from the headers' bytes.
fn parse_headers(h: &[u8]) -> Option<(Vec<Section>, (u32, u32))> {
    let u16_at = |o: usize| h.get(o..o + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
    let u32_at = |o: usize| h.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    if h.get(..2)? != b"MZ" {
        return None;
    }
    let nt = u32_at(0x3c)? as usize;
    if h.get(nt..nt + 4)? != b"PE\0\0" {
        return None;
    }
    let count = u16_at(nt + 6)? as usize;
    let opt_size = u16_at(nt + 20)? as usize;
    let opt = nt + 24;
    // PE32+ only: its data directories start at +0x70.
    if u16_at(opt)? != 0x20b {
        return None;
    }
    let exception = (u32_at(opt + 0x70 + 3 * 8)?, u32_at(opt + 0x70 + 3 * 8 + 4)?);
    let first = opt + opt_size;
    let mut out = Vec::new();
    for i in 0..count.min(96) {
        let s = first + i * 40;
        let size = u32_at(s + 8)?.max(u32_at(s + 16)?);
        out.push(Section { rva: u32_at(s + 12)?, size, exec: u32_at(s + 36)? & 0x2000_0000 != 0 });
    }
    Some((out, exception))
}

/// The image as the questions need it.
struct Image {
    base: usize,
    sections: Vec<Section>,
    /// `.pdata`: (begin, end) of each function, by begin.
    funcs: Vec<(u32, u32)>,
}

fn read(at: usize, n: usize) -> Option<Vec<u8>> {
    use windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory;
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    if at == 0 {
        return None;
    }
    let mut out = vec![0u8; n];
    let mut done = 0usize;
    // SAFETY: the kernel copies at most `n` bytes into `out`, and fails where
    // there is nothing to read.
    let ok = unsafe { ReadProcessMemory(GetCurrentProcess(), at as *const _, out.as_mut_ptr().cast(), n, &mut done) };
    (ok != 0 && done == n).then_some(out)
}

impl Image {
    fn load(base: usize) -> Option<Image> {
        let (sections, (exc_rva, exc_size)) = parse_headers(&read(base, 0x1000)?)?;
        let mut funcs = Vec::new();
        if exc_rva != 0 && exc_size as usize <= 64 << 20 {
            let table = read(base + exc_rva as usize, exc_size as usize / 12 * 12)?;
            for e in table.chunks_exact(12) {
                let (b, en) = (u32::from_le_bytes([e[0], e[1], e[2], e[3]]), u32::from_le_bytes([e[4], e[5], e[6], e[7]]));
                if b < en {
                    funcs.push((b, en));
                }
            }
            funcs.sort_unstable();
        }
        Some(Image { base, sections, funcs })
    }

    /// The function (a `.pdata` entry) holding `rva`.
    fn function_of(&self, rva: u32) -> Option<(u32, u32)> {
        let i = self.funcs.partition_point(|f| f.0 <= rva).checked_sub(1)?;
        self.funcs.get(i).copied().filter(|f| rva < f.1)
    }

    /// Calls `each(rva, bytes)` over a section's memory in pieces (the end of
    /// each piece a little over the start of the next).
    fn walk(&self, s: &Section, each: &mut dyn FnMut(u32, &[u8], bool)) {
        let mut at = 0usize;
        while at < s.size as usize {
            let n = CHUNK.min(s.size as usize - at);
            let last = at + n >= s.size as usize;
            let bytes = read(self.base + s.rva as usize + at, n).or_else(|| {
                // (A hole in the section: take it a page at a time.)
                let mut v = vec![0u8; n];
                for (i, page) in v.chunks_mut(0x1000).enumerate() {
                    if let Some(b) = read(self.base + s.rva as usize + at + i * 0x1000, page.len()) {
                        page.copy_from_slice(&b);
                    }
                }
                Some(v)
            });
            let Some(bytes) = bytes else { break };
            let used = {
                let mut used = bytes.len();
                each(s.rva + at as u32, &bytes, last);
                // `each` reports how far it got through `consumed`.
                CONSUMED.with(|c| {
                    if c.get() != 0 {
                        used = c.get();
                        c.set(0);
                    }
                });
                used
            };
            at += used.max(1);
        }
    }
}

thread_local! {
    /// How many bytes the last piece's decoding used (to start the next where
    /// an instruction was cut).
    static CONSUMED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Read,
    Write,
    Lea,
    Call,
    Jump,
    Branch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Hit {
    from: u32,
    to: u32,
    kind: Kind,
}

/// Every instruction in `bytes` (code at image offset `rva0`) that refers to one
/// of `targets`: by an address relative to the instruction pointer, or by a
/// branch. Sets how far it got (an instruction cut by the end is left to the
/// next piece unless `last`).
fn sweep_bytes(bytes: &[u8], rva0: u32, targets: &HashSet<u32>, last: bool, hits: &mut Vec<Hit>) {
    let mut d = Decoder::with_ip(64, bytes, u64::from(rva0), DecoderOptions::NONE);
    let mut ins = Instruction::default();
    while d.can_decode() {
        if !last && d.position() + 16 > bytes.len() {
            break;
        }
        d.decode_out(&mut ins);
        if ins.is_invalid() {
            continue;
        }
        let from = ins.ip() as u32;
        if ins.is_ip_rel_memory_operand() {
            let to = ins.ip_rel_memory_address();
            if to <= u64::from(u32::MAX) && targets.contains(&(to as u32)) {
                let kind = if ins.mnemonic() == Mnemonic::Lea {
                    Kind::Lea
                } else if ins.op0_kind() == OpKind::Memory && !matches!(ins.mnemonic(), Mnemonic::Cmp | Mnemonic::Test | Mnemonic::Bt) {
                    Kind::Write
                } else {
                    Kind::Read
                };
                hits.push(Hit { from, to: to as u32, kind });
            }
        }
        let branch = match ins.flow_control() {
            FlowControl::Call => Some(Kind::Call),
            FlowControl::UnconditionalBranch => Some(Kind::Jump),
            FlowControl::ConditionalBranch => Some(Kind::Branch),
            _ => None,
        };
        if let Some(kind) = branch {
            let to = ins.near_branch_target();
            if to != 0 && to <= u64::from(u32::MAX) && targets.contains(&(to as u32)) {
                hits.push(Hit { from, to: to as u32, kind });
            }
        }
    }
    CONSUMED.with(|c| c.set(d.position()));
}

/// What one function does, found from its decoded instructions.
#[derive(Debug, Default, PartialEq, Eq)]
struct Summary {
    instructions: usize,
    calls: Vec<u32>,
    reads: Vec<u32>,
    writes: Vec<u32>,
    constants: Vec<u64>,
    /// `mov r, gs:[0x58]`: reads the thread-local block (the loader's
    /// thunk makes this a call, so it is rare here).
    uses_gs: bool,
}

fn summarize(bytes: &[u8], rva0: u32) -> Summary {
    let mut s = Summary::default();
    let mut d = Decoder::with_ip(64, bytes, u64::from(rva0), DecoderOptions::NONE);
    let mut ins = Instruction::default();
    let push = |v: &mut Vec<u32>, x: u32| {
        if !v.contains(&x) && v.len() < 60 {
            v.push(x);
        }
    };
    while d.can_decode() {
        d.decode_out(&mut ins);
        if ins.is_invalid() {
            continue;
        }
        s.instructions += 1;
        if ins.flow_control() == FlowControl::Call {
            let to = ins.near_branch_target();
            if to != 0 {
                push(&mut s.calls, to as u32);
            }
        }
        if ins.is_ip_rel_memory_operand() && ins.mnemonic() != Mnemonic::Call {
            let to = ins.ip_rel_memory_address();
            if to <= u64::from(u32::MAX) {
                let write = ins.mnemonic() != Mnemonic::Lea
                    && ins.op0_kind() == OpKind::Memory
                    && !matches!(ins.mnemonic(), Mnemonic::Cmp | Mnemonic::Test);
                push(if write { &mut s.writes } else { &mut s.reads }, to as u32);
            }
        }
        if ins.segment_prefix() == iced_x86::Register::GS {
            s.uses_gs = true;
        }
        for i in 0..ins.op_count() {
            let v = match ins.op_kind(i) {
                OpKind::Immediate64 => ins.immediate64(),
                OpKind::Immediate32 | OpKind::Immediate32to64 => ins.immediate32to64() as u64,
                _ => continue,
            };
            // Hash-like constants only (small numbers are everywhere).
            if v > 0xffff && !s.constants.contains(&v) && s.constants.len() < 24 {
                s.constants.push(v);
            }
        }
    }
    s
}

/// Up to `n` instructions from `rva0` as text, with image offsets for addresses.
fn disassemble(bytes: &[u8], rva0: u32, n: usize) -> Vec<String> {
    let mut d = Decoder::with_ip(64, bytes, u64::from(rva0), DecoderOptions::NONE);
    let mut f = IntelFormatter::new();
    f.options_mut().set_hex_prefix("0x");
    f.options_mut().set_hex_suffix("");
    f.options_mut().set_branch_leading_zeros(false);
    f.options_mut().set_displacement_leading_zeros(false);
    let mut out = Vec::new();
    let mut ins = Instruction::default();
    while d.can_decode() && out.len() < n.min(DIS_MAX) {
        d.decode_out(&mut ins);
        let mut text = String::new();
        f.format(&ins, &mut text);
        out.push(format!("+{:#x}  {text}", ins.ip()));
    }
    out
}

/// `needle` in `hay`, ignoring case (ASCII).
fn find_ci(hay: &[u8], needle: &[u8]) -> Vec<usize> {
    if needle.is_empty() || hay.len() < needle.len() {
        return Vec::new();
    }
    let lower: Vec<u8> = needle.iter().map(u8::to_ascii_lowercase).collect();
    let first = lower[0];
    let mut at = Vec::new();
    for i in 0..=hay.len() - lower.len() {
        if hay[i].to_ascii_lowercase() == first && hay[i..i + lower.len()].iter().zip(&lower).all(|(a, b)| a.to_ascii_lowercase() == *b) {
            at.push(i);
        }
    }
    at
}

/// The printable ASCII string round `at` in `bytes`: (its start, text).
fn string_round(bytes: &[u8], at: usize) -> (usize, String) {
    let printable = |b: u8| (0x20..0x7f).contains(&b);
    let mut s = at;
    while s > 0 && at - s < 100 && printable(bytes[s - 1]) {
        s -= 1;
    }
    let mut e = at;
    while e < bytes.len() && e - at < 100 && printable(bytes[e]) {
        e += 1;
    }
    (s, String::from_utf8_lossy(&bytes[s..e]).into_owned())
}

/// The fields (offset, value) of a pool object's bytes that look like a pointer
/// to storage holding `p`: they are at or below it by less than `reach`.
fn storage_holding(obj: &[u8], p: usize, reach: usize, ptr_ok: &dyn Fn(usize) -> bool) -> Vec<(usize, usize)> {
    obj.chunks_exact(8)
        .enumerate()
        .filter_map(|(i, w)| {
            let q = u64::from_le_bytes([w[0], w[1], w[2], w[3], w[4], w[5], w[6], w[7]]) as usize;
            (ptr_ok(q) && q <= p && p - q < reach).then_some((i * 8, q))
        })
        .collect()
}

fn parse_hex(t: &str) -> Option<u32> {
    u32::from_str_radix(t.trim().trim_start_matches('+').trim_start_matches("0x"), 16).ok()
}

/// A question.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Query {
    Xref(Vec<u32>),
    Function(u32),
    Dis(u32, usize),
    Strings(String),
    Rtti(String),
    /// The global that holds the pointer, and the pool initialiser's offset.
    PoolOf(u32, u32),
    /// The vtable of the object a global points to.
    VtableOf(u32),
    /// The object a global points to: from this offset, this many bytes.
    Peek(u32, usize, usize),
    /// A pool (its global): how many live slots to show, and how many bytes of each.
    Slots(u32, usize, usize),
    /// The first bytes of each of these addresses, as hex.
    Bytes(Vec<u32>),
    /// The objects reachable from an absolute address (a ped, say): its words that point to
    /// objects with a vtable in the image, this many bytes of each, this many levels down.
    Graph(usize, usize, usize),
    /// Raw words at an absolute address.
    Mem(usize, usize),
    /// The components of an entity (its id, as a ped's `+0x9c`) in the game's entity tables, and
    /// this many bytes of each.
    Ecs(u32, usize),
    /// The task trees of a ped (its entity id): each tree's tasks, with their class names where
    /// the class hash is one of the known task names.
    Tasks(u32),
    /// Every ped within this many metres of the player: where it is, and its task trees.
    TasksNear(u32),
    /// Where in the code these bytes are (`??`: any byte).
    Find(Vec<Option<u8>>),
    /// Where in the process's writable memory these bytes are (`None`: the camera's right and
    /// forward rows, read now), with the bytes around each place.
    Scan(Option<Vec<u8>>),
}

fn parse_queries(text: &str) -> Vec<Query> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        let mut parts = line.split_whitespace();
        let Some(word) = parts.next() else { continue };
        let rest: Vec<&str> = parts.collect();
        match word.to_ascii_lowercase().as_str() {
            "xref" | "callers" => {
                let addrs: Vec<u32> = rest.iter().filter_map(|a| parse_hex(a)).collect();
                if !addrs.is_empty() {
                    out.push(Query::Xref(addrs));
                }
            }
            "fn" | "function" => out.extend(rest.first().and_then(|a| parse_hex(a)).map(Query::Function)),
            "dis" => {
                if let Some(a) = rest.first().and_then(|a| parse_hex(a)) {
                    out.push(Query::Dis(a, rest.get(1).and_then(|n| n.parse().ok()).unwrap_or(24)));
                }
            }
            "bytes" => {
                let addrs: Vec<u32> = rest.iter().filter_map(|a| parse_hex(a)).collect();
                if !addrs.is_empty() {
                    out.push(Query::Bytes(addrs));
                }
            }
            "slots" => {
                if let Some(g) = rest.first().and_then(|a| parse_hex(a)) {
                    out.push(Query::Slots(g, rest.get(1).and_then(|n| n.parse().ok()).unwrap_or(4), rest.get(2).and_then(|n| n.parse().ok()).unwrap_or(64)));
                }
            }
            "vtof" => out.extend(rest.first().and_then(|a| parse_hex(a)).map(Query::VtableOf)),
            "peek" => {
                if let Some(g) = rest.first().and_then(|a| parse_hex(a)) {
                    let off = rest.get(1).and_then(|a| parse_hex(a)).unwrap_or(0) as usize;
                    out.push(Query::Peek(g, off, rest.get(2).and_then(|n| n.parse().ok()).unwrap_or(64)));
                }
            }
            "poolof" => {
                if let Some(g) = rest.first().and_then(|a| parse_hex(a)) {
                    out.push(Query::PoolOf(g, rest.get(1).and_then(|a| parse_hex(a)).unwrap_or(0x16c_be00)));
                }
            }
            "graph" => {
                if let Some(a) = rest.first().and_then(|a| usize::from_str_radix(a.trim_start_matches("0x"), 16).ok()) {
                    let n = rest.get(1).and_then(|a| usize::from_str_radix(a.trim_start_matches("0x"), 16).ok()).unwrap_or(0x200);
                    out.push(Query::Graph(a, n.min(0x2000), rest.get(2).and_then(|n| n.parse().ok()).unwrap_or(1).min(4)));
                }
            }
            "ecs" => {
                if let Some(id) = rest.first().and_then(|a| u32::from_str_radix(a.trim_start_matches("0x"), 16).ok()) {
                    let n = rest.get(1).and_then(|a| usize::from_str_radix(a.trim_start_matches("0x"), 16).ok()).unwrap_or(0x40);
                    out.push(Query::Ecs(id, n.min(0x400)));
                }
            }
            "tasksnear" => out.push(Query::TasksNear(rest.first().and_then(|a| a.parse().ok()).unwrap_or(25))),
            "tasks" => {
                if let Some(id) = rest.first().and_then(|a| u32::from_str_radix(a.trim_start_matches("0x"), 16).ok()) {
                    out.push(Query::Tasks(id));
                }
            }
            "mem" => {
                if let Some(a) = rest.first().and_then(|a| usize::from_str_radix(a.trim_start_matches("0x"), 16).ok()) {
                    let n = rest.get(1).and_then(|a| usize::from_str_radix(a.trim_start_matches("0x"), 16).ok()).unwrap_or(0x100);
                    out.push(Query::Mem(a, n.min(0x1000)));
                }
            }
            "find" if !rest.is_empty() => {
                let pat: Vec<Option<u8>> = rest.iter().map(|b| u8::from_str_radix(b, 16).ok()).collect();
                if pat.first().is_some_and(Option::is_some) {
                    out.push(Query::Find(pat));
                }
            }
            "scan" if !rest.is_empty() => out.push(Query::Scan(Some(rest.iter().filter_map(|b| u8::from_str_radix(b, 16).ok()).collect()))),
            "camscan" => out.push(Query::Scan(None)),
            "strings" if !rest.is_empty() => out.push(Query::Strings(rest.join(" "))),
            "rtti" if !rest.is_empty() => out.push(Query::Rtti(rest.join(" "))),
            _ => {}
        }
    }
    out
}

struct Log {
    lines: usize,
}

impl Log {
    fn say(&mut self, text: String) {
        if self.lines < LINES_MAX {
            tracing::info!("mp code: {text}");
        } else if self.lines == LINES_MAX {
            tracing::info!("mp code: (more than {LINES_MAX} lines: the rest is left out)");
        }
        self.lines += 1;
    }
}

fn fmt_fn(img: &Image, rva: u32) -> String {
    match img.function_of(rva) {
        Some((b, _)) => format!("+{rva:#x} (fn +{b:#x}+{:#x})", rva - b),
        None => format!("+{rva:#x} (no fn)"),
    }
}

/// The object the pointer in `global` points to, and its first word.
fn object_of(img: &Image, global: u32) -> Option<(usize, usize)> {
    let word = |at: usize| read(at, 8).map(|b| u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]) as usize);
    let p = word(img.base + global as usize).filter(|&p| p != 0)?;
    Some((p, word(p)?))
}

/// Whether `v` points into the image's data (not code): a vtable's place.
fn in_data(img: &Image, v: usize) -> Option<u32> {
    let rva = v.checked_sub(img.base)? as u32;
    img.sections.iter().any(|s| !s.exec && rva >= s.rva && rva < s.rva + s.size).then_some(rva)
}

fn in_code(img: &Image, v: usize) -> Option<u32> {
    let rva = v.checked_sub(img.base)? as u32;
    img.sections.iter().any(|s| s.exec && rva >= s.rva && rva < s.rva + s.size).then_some(rva)
}

fn graph(img: &Image, at: usize, n: usize, depth: usize, indent: usize, seen: &mut std::collections::HashSet<usize>, log: &mut Log) {
    let word = |a: usize| read(a, 8).map(|b| u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]) as usize);
    let Some(bytes) = read(at, n / 8 * 8) else {
        log.say(format!("{:indent$}{at:#x}: not readable", ""));
        return;
    };
    let pad = " ".repeat(indent);
    for (i, w) in bytes.chunks(8).enumerate() {
        let v = u64::from_le_bytes([w[0], w[1], w[2], w[3], w[4], w[5], w[6], w[7]]) as usize;
        let off = i * 8;
        if v < 0x10000 || v > 0x7fff_ffff_ffff {
            continue;
        }
        if let Some(rva) = in_data(img, v) {
            let f0 = word(v).and_then(|f| in_code(img, f)).map_or(String::new(), |f| format!(" fn0 +{f:#x}"));
            log.say(format!("{pad}+{off:#x}: image data +{rva:#x}{f0}"));
            continue;
        }
        if in_code(img, v).is_some() {
            continue;
        }
        // A heap object with a vtable in the image.
        let Some(vt) = word(v).and_then(|f| in_data(img, f)) else { continue };
        let f0 = word(img.base + vt as usize).and_then(|f| in_code(img, f)).map_or(String::new(), |f| format!(" fn0 +{f:#x}"));
        let again = !seen.insert(v);
        log.say(format!("{pad}+{off:#x} -> {v:#x} vt +{vt:#x}{f0}{}", if again { " (seen)" } else { "" }));
        if depth > 0 && !again {
            graph(img, v, n, depth - 1, indent + 2, seen, log);
        }
    }
}

/// The game's entity tables (2026-12-03, from its component getters such as `+0x5049640`): an
/// entity id's bits 17-21 pick an archetype at `ARCHETYPES + n * 0x238`; the archetype has its
/// columns per entity at `+0x14`, a `u16` slot table at `+0x20` (entity index * columns +
/// column), a byte per component type at `+0x40 + type` (its column, 0xff: none) and the
/// columns' storage at `+0x30` (per column: base, stride).
const ARCHETYPES: usize = 0xabb_f3b0;

fn ecs(img: &Image, id: u32, n: usize, log: &mut Log) {
    let word = |a: usize| read(a, 8).map(|b| u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]) as usize);
    let arch_index = (id >> 17) & 0x1f;
    let arch = img.base + ARCHETYPES + arch_index as usize * 0x238;
    let Some(head) = read(arch, 0x238) else {
        log.say(format!("ecs {id:#x}: archetype {arch_index} not readable"));
        return;
    };
    let columns = u32::from_le_bytes([head[0x14], head[0x15], head[0x16], head[0x17]]) as usize;
    let table = usize::from_le_bytes(head[0x20..0x28].try_into().unwrap_or_default());
    let storage = usize::from_le_bytes(head[0x30..0x38].try_into().unwrap_or_default());
    let index = (id & 0x1ffff) as usize;
    log.say(format!("ecs {id:#x}: archetype {arch_index} at +{:#x}, {columns} columns, table {table:#x}, storage {storage:#x}", ARCHETYPES + arch_index as usize * 0x238));
    if columns == 0 || table == 0 || storage == 0 {
        return;
    }
    for ty in 0..(0x238 - 0x40) {
        let col = head[0x40 + ty] as usize;
        if col == 0xff || col >= columns {
            continue;
        }
        let Some(slot) = read(table + (index * columns + col) * 2, 2).map(|b| u16::from_le_bytes([b[0], b[1]])) else { continue };
        if slot == 0xffff {
            log.say(format!("  type {ty:#x} col {col}: none"));
            continue;
        }
        let (Some(base), Some(stride)) = (word(storage + col * 16), word(storage + col * 16 + 8)) else { continue };
        let at = base + slot as usize * stride;
        let first: Vec<String> = read(at, n.min(stride.max(8)) / 8 * 8)
            .map(|b| b.chunks(8).map(|w| format!("{:x}", u64::from_le_bytes([w[0], w[1], w[2], w[3], w[4], w[5], w[6], w[7]]))).collect())
            .unwrap_or_default();
        log.say(format!("  type {ty:#x} col {col}: {at:#x} (stride {stride:#x}) {}", first.join(" ")));
        let mut seen = std::collections::HashSet::new();
        graph(img, at, n.min(stride.max(8)), 0, 4, &mut seen, log);
    }
}

/// `joaat`, lower case: the game's class ids are this hash of the class's name.
fn joaat(s: &str) -> u32 {
    let mut h: u32 = 0;
    for c in s.bytes() {
        h = h.wrapping_add(u32::from(c.to_ascii_lowercase()));
        h = h.wrapping_add(h << 10);
        h ^= h >> 6;
    }
    h = h.wrapping_add(h << 3);
    h ^= h >> 11;
    h.wrapping_add(h << 15)
}

/// Task class names to recognise class ids by (the game's earlier titles' names).
const TASK_NAMES: &str = "aiTask CTask CTaskFSMClone CTaskMotionBase CTaskMotionPed CTaskMotionPedLowLod CTaskHumanLocomotion CTaskMotionAiming CTaskMotionInAutomobile CTaskMotionOnBicycle CTaskMotionSwimming CTaskMotionStrafing CTaskMotionTennis CTaskWander CTaskWanderInArea CTaskWanderingScenario CTaskWanderingInRadiusScenario CTaskUnalerted CTaskAmbientClips CTaskUseScenario CTaskUseSequence CTaskUseVehicleScenario CTaskScenario CTaskScenarioFlee CTaskChatScenario CTaskCowerScenario CTaskDoNothing CTaskPause CTaskPlayerOnFoot CTaskPlayerIdles CTaskPlayerWeapon CTaskMoveStandStill CTaskMoveWander CTaskMoveGoToPoint CTaskMoveGoToPointAndStandStill CTaskMoveFollowNavMesh CTaskMoveFollowPointRoute CTaskComplexControlMovement CTaskMoveInAir CTaskMoveSlideToCoord CTaskMoveAchieveHeading CTaskMoveFaceTarget CTaskMoveBlend CTaskMoveTrackingEntity CTaskGoToPointAnyMeans CTaskGoToPointAiming CTaskGoToScenario CTaskSmartFlee CTaskReactAndFlee CTaskThreatResponse CTaskCombat CTaskPolice CTaskSequence CTaskSequenceList CTaskNMControl CTaskNMBehaviour CTaskFall CTaskJump CTaskClimbLadder CTaskInVehicleBasic CTaskEnterVehicle CTaskExitVehicle CTaskVehicleGoToAutomobileNew CTaskControlVehicle CTaskCarDriveWander CTaskDyingDead CTaskInjured CTaskAnimatedAttach CTaskRunClip CTaskRunNamedClip CTaskScriptedAnimation CTaskSynchronizedScene CTaskWatchedFlee CTaskAmbulancePatrol CTaskPolicePatrol CTaskTakeOffPedVariationProp CTaskShockingEvent CTaskShockingEventWatch CTaskConversationHelper CTaskMobilePhone CTaskComplexGetOffBoat CTaskGetUp CTaskCrouch CTaskAimGun CTaskGun CTaskReloadGun CTaskWeapon CTaskMeleeActionResult CTaskMelee CTaskSwapWeapon CTaskTriggerLookAt CTaskLookAt CTaskSay CTaskSayAudio CTaskAmbientLookAtEvent CTaskIncapacitated CTaskHandsUp CTaskStandGuard CTaskStandGuardFSM CTaskGotoPointAiming CTaskFollowLeaderInFormation CTaskFollowLeaderAnyMeans CTaskSmartFlee CTaskDefault CTaskPedDefault CTaskPlayerControl CTaskNetworkClone CTaskNetworkComponent CTaskMotionPedDefault CTaskIdle CTaskStandStill CTaskAlign";

fn task_name(hash: u32) -> Option<&'static str> {
    TASK_NAMES.split_whitespace().find(|n| joaat(n) == hash)
}

/// A task object's class id: its vtable's third function is `mov rax, rdx; mov dword [rdx],
/// imm32; ret` (2026-12-03, `+0x461bec0` and its kind).
fn class_hash(img: &Image, obj: usize) -> Option<u32> {
    let word = |a: usize| read(a, 8).map(|b| u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]) as usize);
    let vt = word(obj)?;
    in_data(img, vt)?;
    let f = word(vt + 16)?;
    let b = read(f, 10)?;
    (b[0..5] == [0x48, 0x89, 0xd0, 0xc7, 0x02] && b[9] == 0xc3).then(|| u32::from_le_bytes([b[5], b[6], b[7], b[8]]))
}

fn tasks(img: &Image, id: u32, log: &mut Log) {
    let word = |a: usize| read(a, 8).map(|b| u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]) as usize);
    let arch_index = (id >> 17) & 0x1f;
    let arch = img.base + ARCHETYPES + arch_index as usize * 0x238;
    let Some(head) = read(arch, 0x238) else { return };
    let columns = u32::from_le_bytes([head[0x14], head[0x15], head[0x16], head[0x17]]) as usize;
    let table = usize::from_le_bytes(head[0x20..0x28].try_into().unwrap_or_default());
    let storage = usize::from_le_bytes(head[0x30..0x38].try_into().unwrap_or_default());
    let col = head[0x40 + 0x34] as usize;
    let index = (id & 0x1ffff) as usize;
    let slot = read(table + (index * columns + col) * 2, 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
    let (Some(slot), Some(base), Some(stride)) = (slot, word(storage + col * 16), word(storage + col * 16 + 8)) else {
        log.say(format!("tasks {id:#x}: no intelligence component"));
        return;
    };
    if slot == 0xffff {
        log.say(format!("tasks {id:#x}: no intelligence component"));
        return;
    }
    let comp = base + slot as usize * stride;
    log.say(format!("tasks {id:#x}: intelligence {comp:#x}"));
    for (i, off) in [0x650usize, 0x658, 0x660, 0x668].iter().enumerate() {
        let Some(tree) = word(comp + off).filter(|t| *t > 0x10000) else { continue };
        let Some(raw) = read(tree, 0xb8) else { continue };
        let mut row = Vec::new();
        for k in (0x20..0xa0).step_by(8) {
            let p = usize::from_le_bytes(raw[k..k + 8].try_into().unwrap_or_default());
            if p < 0x10000 {
                continue;
            }
            let hash = class_hash(img, p);
            let vt = word(p).and_then(|v| in_data(img, v)).unwrap_or(0);
            row.push(format!("+{k:#x}:{p:#x}/vt+{vt:#x}/{}", hash.map_or("?".to_owned(), |h| task_name(h).map_or(format!("{h:#010x}"), str::to_owned))));
        }
        log.say(format!("  tree {i} (+{off:#x}) {tree:#x}: {}", row.join(" ")));
    }
}

/// A ped's world position: 32 m cells (`+0x7c`, two i16) plus the local position (`+0x70`).
fn ped_pos(ped: usize) -> Option<[f32; 3]> {
    let b = read(ped + 0x70, 0x10)?;
    let f = |i: usize| f32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    let (cx, cy) = (f32::from(i16::from_le_bytes([b[12], b[13]])), f32::from(i16::from_le_bytes([b[14], b[15]])));
    Some([cx * 32.0 + f(0), cy * 32.0 + f(4), f(8)])
}

fn tasks_near(img: &Image, radius: f32, log: &mut Log) {
    let word = |a: usize| read(a, 8).map(|b| u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]) as usize);
    let (Some(player), Some(pool)) = (word(img.base + 0xab5_6e38), word(img.base + 0xabb_6918)) else { return };
    let (Some(storage), Some(meta)) = (word(pool), read(pool + 8, 8)) else { return };
    let elem = u32::from_le_bytes([meta[0], meta[1], meta[2], meta[3]]) as usize;
    let cap = u32::from_le_bytes([meta[4], meta[5], meta[6], meta[7]]) as usize;
    let (Some(me), Some(class)) = (ped_pos(player), word(player)) else { return };
    for i in 0..cap.min(2000) {
        let p = storage + i * elem;
        if word(p) != Some(class) {
            continue;
        }
        let Some(at) = ped_pos(p) else { continue };
        let d = ((at[0] - me[0]).powi(2) + (at[1] - me[1]).powi(2)).sqrt();
        if d > radius {
            continue;
        }
        let id = read(p + 0x9c, 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        log.say(format!("ped {p:#x} id {id:#x} at ({:.1}, {:.1}) {d:.1} m{}", at[0], at[1], if p == player { " (player)" } else { "" }));
        tasks(img, id, log);
    }
}

/// The camera object's matrix (as the multiplayer mod reads it: `[+0xabbe2e8]+0x90`).
const CAMERA_AT: usize = 0xabb_e2e8;
const CAMERA_MATRIX: usize = 0x90;

/// Every place in the process's committed read-write memory holding `pat` (the camera's right
/// and forward rows when `None`), with 0x40 bytes before and 0x100 after each.
fn scan(img: &Image, pat: Option<&[u8]>, log: &mut Log) {
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_READWRITE, VirtualQuery};
    let word = |a: usize| read(a, 8).map(|b| u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]) as usize);
    let (pat, source) = match pat {
        Some(p) if p.len() >= 4 => (p.to_vec(), 0),
        Some(_) => return,
        None => {
            let Some(cam) = word(img.base + CAMERA_AT) else { return };
            let at = cam + CAMERA_MATRIX;
            let Some(right) = read(at, 12) else { return };
            let Some(fwd) = read(at + 0x10, 12) else { return };
            (right.into_iter().chain([0u8; 4]).chain(fwd).collect(), at)
        }
    };
    let began = Instant::now();
    let mut hits: Vec<usize> = Vec::new();
    let mut at = 0x10000usize;
    let mut scanned = 0usize;
    while at < 0x7fff_0000_0000 && hits.len() < 40 && began.elapsed() < Duration::from_secs(20) {
        let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        // SAFETY: VirtualQuery fills `info` for the region at `at` of this process.
        if unsafe { VirtualQuery(at as *const _, &mut info, std::mem::size_of::<MEMORY_BASIC_INFORMATION>()) } == 0 {
            break;
        }
        let (start, size) = (info.BaseAddress as usize, info.RegionSize);
        if info.State == MEM_COMMIT && info.Protect == PAGE_READWRITE && size <= 0x4000_0000 {
            let mut off = 0usize;
            while off < size {
                let n = (size - off).min(0x10_0000);
                if let Some(b) = read(start + off, n + if off + n < size { pat.len() - 1 } else { 0 }) {
                    for (i, w) in b.windows(pat.len()).enumerate() {
                        if w == &pat[..] && start + off + i != source {
                            hits.push(start + off + i);
                        }
                    }
                    scanned += n;
                }
                off += n;
            }
        }
        at = start + size.max(0x1000);
    }
    log.say(format!("scan {} ({} bytes; source {source:#x}): {} places in {} MB, {:.1} s", pat.iter().map(|b| format!("{b:02x}")).collect::<String>(), pat.len(), hits.len(), scanned >> 20, began.elapsed().as_secs_f32()));
    for h in hits.into_iter().take(24) {
        log.say(format!("  at {h:#x}"));
        if let Some(b) = read(h - 0x40, 0x140) {
            for (i, row) in b.chunks(32).enumerate() {
                let words: Vec<String> = row.chunks(4).map(|w| format!("{:08x}", u32::from_le_bytes([w[0], w[1], w[2], w[3]]))).collect();
                log.say(format!("    {:+5}: {}", i as isize * 32 - 0x40, words.join(" ")));
            }
        }
    }
}

fn run_queries(img: &Image, queries: &[Query], log: &mut Log) {
    // A `vtof` is an `xref` of the vtable it finds.
    let mut expanded: Vec<Query> = Vec::new();
    for q in queries {
        if let Query::VtableOf(g) = q {
            match object_of(img, *g) {
                None => log.say(format!("vtof +{g:#x}: the pointer there is null or unreadable now")),
                Some((p, v)) => {
                    let end = img.sections.iter().map(|s| s.rva as usize + s.size as usize).max().unwrap_or(0);
                    if (img.base..img.base + end).contains(&v) {
                        log.say(format!("vtof +{g:#x}: object {p:#x}, its vtable is +{:#x}", v - img.base));
                        expanded.push(Query::Xref(vec![(v - img.base) as u32]));
                    } else {
                        log.say(format!("vtof +{g:#x}: object {p:#x}, its first word {v:#x} is not in the image"));
                    }
                }
            }
        } else {
            expanded.push(q.clone());
        }
    }
    let queries = &expanded[..];
    // One pass over the code answers every `xref` of the file.
    let targets: HashSet<u32> = queries.iter().filter_map(|q| if let Query::Xref(a) = q { Some(a.clone()) } else { None }).flatten().collect();
    if !targets.is_empty() {
        let began = Instant::now();
        let mut hits: Vec<Hit> = Vec::new();
        for s in img.sections.iter().filter(|s| s.exec) {
            img.walk(s, &mut |rva0, bytes, last| sweep_bytes(bytes, rva0, &targets, last, &mut hits));
        }
        log.say(format!("xref: {} references in {:.1} s", hits.len(), began.elapsed().as_secs_f32()));
        let mut asked: Vec<u32> = targets.iter().copied().collect();
        asked.sort_unstable();
        for t in asked {
            let mine: Vec<&Hit> = hits.iter().filter(|h| h.to == t).collect();
            let count = |k: Kind| mine.iter().filter(|h| h.kind == k).count();
            log.say(format!(
                "xref +{t:#x}: {} in all (read {}, write {}, lea {}, call {}, jump {}, branch {})",
                mine.len(),
                count(Kind::Read),
                count(Kind::Write),
                count(Kind::Lea),
                count(Kind::Call),
                count(Kind::Jump),
                count(Kind::Branch)
            ));
            // Writes, address-takes, calls and jumps first: they say how a thing is made.
            let mut order: Vec<&&Hit> = mine.iter().collect();
            order.sort_by_key(|h| (matches!(h.kind, Kind::Read | Kind::Branch), h.from));
            for h in order.into_iter().take(HITS_MAX) {
                log.say(format!("  {:?} from {} -> +{t:#x}", h.kind, fmt_fn(img, h.from)));
            }
        }
    }
    for q in queries {
        match q {
            Query::Xref(_) => {}
            Query::PoolOf(global, init) => pool_of(img, *global, *init, log),
            Query::VtableOf(_) => {}
            Query::Slots(g, count, bytes) => slots(img, *g, *count, *bytes, log),
            Query::Bytes(addrs) => {
                for a in addrs {
                    match read(img.base + *a as usize, 48) {
                        Some(b) => log.say(format!("bytes +{a:#x}: {}", b.iter().map(|x| format!("{x:02x}")).collect::<String>())),
                        None => log.say(format!("bytes +{a:#x}: not readable")),
                    }
                }
            }
            Query::Graph(a, n, depth) => {
                log.say(format!("graph {a:#x} ({n:#x} bytes, {depth} levels):"));
                graph(img, *a, *n, *depth, 2, &mut std::collections::HashSet::new(), log);
            }
            Query::Ecs(id, n) => ecs(img, *id, *n, log),
            Query::Tasks(id) => tasks(img, *id, log),
            Query::TasksNear(r) => tasks_near(img, *r as f32, log),
            Query::Find(pat) => {
                let mut at: std::collections::BTreeSet<u32> = std::collections::BTreeSet::new();
                for s in img.sections.iter().filter(|s| s.exec) {
                    img.walk(s, &mut |rva0, bytes, _| {
                        for (i, w) in bytes.windows(pat.len()).enumerate() {
                            if pat.iter().zip(w).all(|(p, b)| p.is_none_or(|p| p == *b)) {
                                at.insert(rva0 + i as u32);
                            }
                        }
                    });
                }
                log.say(format!("find {}: {} places", pat.iter().map(|b| b.map_or("??".to_owned(), |b| format!("{b:02x}"))).collect::<Vec<_>>().join(" "), at.len()));
                for a in at.into_iter().take(HITS_MAX) {
                    log.say(format!("  at {}", fmt_fn(img, a)));
                }
            }
            Query::Scan(pat) => scan(img, pat.as_deref(), log),
            Query::Mem(a, n) => match read(*a, *n / 8 * 8) {
                None => log.say(format!("mem {a:#x}: not readable")),
                Some(b) => {
                    for (i, row) in b.chunks(32).enumerate() {
                        let words: Vec<String> = row.chunks(8).map(|w| format!("{:016x}", u64::from_le_bytes([w[0], w[1], w[2], w[3], w[4], w[5], w[6], w[7]]))).collect();
                        log.say(format!("  {:#x}+{:#05x}: {}", a, i * 32, words.join(" ")));
                    }
                }
            },
            Query::Peek(g, off, n) => match object_of(img, *g) {
                None => log.say(format!("peek +{g:#x}: the pointer there is null or unreadable now")),
                Some((p, _)) => {
                    let n = (*n).min(256) / 8 * 8;
                    match read(p + off, n) {
                        None => log.say(format!("peek +{g:#x}: {p:#x}+{off:#x} is not readable")),
                        Some(b) => {
                            log.say(format!("peek +{g:#x}: object {p:#x}, from +{off:#x}:"));
                            for (i, row) in b.chunks(32).enumerate() {
                                let words: Vec<String> = row.chunks(8).map(|w| format!("{:016x}", u64::from_le_bytes([w[0], w[1], w[2], w[3], w[4], w[5], w[6], w[7]]))).collect();
                                log.say(format!("  +{:#05x}: {}", off + i * 32, words.join(" ")));
                            }
                        }
                    }
                }
            },
            Query::Function(a) => match img.function_of(*a) {
                None => log.say(format!("fn +{a:#x}: not in a function of .pdata")),
                Some((b, e)) => {
                    let len = (e - b) as usize;
                    if len > FN_MAX {
                        log.say(format!("fn +{b:#x}: {len:#x} bytes: too large"));
                        continue;
                    }
                    let Some(bytes) = read(img.base + b as usize, len) else {
                        log.say(format!("fn +{b:#x}: not readable"));
                        continue;
                    };
                    let s = summarize(&bytes, b);
                    let list = |v: &[u32]| v.iter().map(|x| format!("+{x:#x}")).collect::<Vec<_>>().join(" ");
                    log.say(format!("fn +{b:#x}..+{e:#x} ({len:#x} bytes, {} instructions){}", s.instructions, if s.uses_gs { " uses gs" } else { "" }));
                    log.say(format!("  calls: {}", list(&s.calls)));
                    log.say(format!("  reads: {}", list(&s.reads)));
                    log.say(format!("  writes: {}", list(&s.writes)));
                    log.say(format!("  constants: {}", s.constants.iter().map(|c| format!("{c:#x}")).collect::<Vec<_>>().join(" ")));
                }
            },
            Query::Dis(a, n) => match read(img.base + *a as usize, (*n).min(DIS_MAX) * 15) {
                None => log.say(format!("dis +{a:#x}: not readable")),
                Some(bytes) => {
                    log.say(format!("dis +{a:#x} ({}):", fmt_fn(img, *a)));
                    for l in disassemble(&bytes, *a, *n) {
                        log.say(format!("  {l}"));
                    }
                }
            },
            Query::Strings(t) | Query::Rtti(t) => {
                let rtti = matches!(q, Query::Rtti(_));
                let mut found = 0usize;
                'sections: for s in img.sections.iter().filter(|s| !s.exec) {
                    img.walk(s, &mut |rva0, bytes, _| {
                        CONSUMED.with(|c| c.set(0));
                        for at in find_ci(bytes, t.as_bytes()) {
                            let (start, text) = string_round(bytes, at);
                            if rtti && !text.starts_with(".?A") {
                                continue;
                            }
                            if found < HITS_MAX {
                                let at_rva = rva0 + start as u32;
                                // A type_info's name is 0x10 into it.
                                log.say(format!("{} +{at_rva:#x}{}: {text}", if rtti { "rtti" } else { "string" }, if rtti { format!(" (type_info +{:#x})", at_rva.saturating_sub(0x10)) } else { String::new() }));
                            }
                            found += 1;
                        }
                    });
                    if found > 5000 {
                        break 'sections;
                    }
                }
                log.say(format!("{} `{t}`: {found} found", if rtti { "rtti" } else { "strings" }));
            }
        }
    }
}

/// `slots`: the live objects of the pool whose global is `global`. A pool object's
/// words are the storage, then the element size (low half) and capacity (high half) of
/// the second (as read from the ped pool: `0x258_00000100`).
fn slots(img: &Image, global: u32, count: usize, bytes: usize, log: &mut Log) {
    let word = |at: usize| read(at, 8).map_or(0usize, |b| u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]) as usize);
    let pool = word(img.base + global as usize);
    let Some(obj) = read(pool, 0x10) else {
        log.say(format!("slots +{global:#x}: the pool is not there now"));
        return;
    };
    let storage = word(pool);
    let (elem, cap) = (u32::from_le_bytes([obj[8], obj[9], obj[10], obj[11]]) as usize, u32::from_le_bytes([obj[12], obj[13], obj[14], obj[15]]) as usize);
    let end = img.sections.iter().map(|s| s.rva as usize + s.size as usize).max().unwrap_or(0);
    log.say(format!("slots +{global:#x}: storage {storage:#x}, element size {elem:#x}, capacity {cap}"));
    if storage == 0 || elem == 0 || elem > 0x10000 || cap == 0 || cap > 100_000 {
        return;
    }
    let bytes = bytes.min(0x100) / 8 * 8;
    let mut shown = 0;
    for i in 0..cap {
        if shown >= count {
            break;
        }
        let Some(b) = read(storage + i * elem, bytes.max(8)) else { continue };
        let v = u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]) as usize;
        if !(img.base..img.base + end).contains(&v) {
            continue;
        }
        shown += 1;
        log.say(format!("  slot {i} at {:#x}, vtable +{:#x}:", storage + i * elem, v - img.base));
        for (r, row) in b.chunks(32).enumerate() {
            let words: Vec<String> = row.chunks(8).map(|w| format!("{:016x}", u64::from_le_bytes([w[0], w[1], w[2], w[3], w[4], w[5], w[6], w[7]]))).collect();
            log.say(format!("    +{:#04x}: {}", r * 32, words.join(" ")));
        }
    }
}

/// `poolof`: the pools (made by functions that call `init`) whose storage
/// holds what the pointer in `global` points to.
fn pool_of(img: &Image, global: u32, init: u32, log: &mut Log) {
    let qword = |at: usize| read(at, 8).map_or(0usize, |b| u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]) as usize);
    let p = qword(img.base + global as usize);
    if p == 0 {
        log.say(format!("poolof +{global:#x}: the pointer there is null now"));
        return;
    }
    let end = img.sections.iter().map(|s| s.rva as usize + s.size as usize).max().unwrap_or(0);
    let ptr_ok = |q: usize| (0x1_0000..0x0000_7fff_ffff_0000).contains(&q) && q.is_multiple_of(8) && !(img.base..img.base + end).contains(&q);
    let began = Instant::now();
    let mut hits = Vec::new();
    let targets: HashSet<u32> = [init].into_iter().collect();
    for s in img.sections.iter().filter(|s| s.exec) {
        img.walk(s, &mut |rva0, bytes, last| sweep_bytes(bytes, rva0, &targets, last, &mut hits));
    }
    let mut makers: Vec<(u32, u32)> = hits.iter().filter(|h| h.kind == Kind::Call).filter_map(|h| img.function_of(h.from)).collect();
    makers.sort_unstable();
    makers.dedup();
    let (mut pools, mut globals) = (0usize, HashSet::new());
    let mut found = 0usize;
    for (b, e) in &makers {
        if (e - b) as usize > FN_MAX {
            continue;
        }
        let Some(bytes) = read(img.base + *b as usize, (e - b) as usize) else { continue };
        for g in summarize(&bytes, *b).writes {
            if !globals.insert(g) {
                continue;
            }
            let pool = qword(img.base + g as usize);
            if !ptr_ok(pool) {
                continue;
            }
            pools += 1;
            let Some(obj) = read(pool, 0x40) else { continue };
            for (off, q) in storage_holding(&obj, p, 0x400_0000, &ptr_ok) {
                found += 1;
                log.say(format!(
                    "poolof: pool global +{g:#x} (made by fn +{b:#x}), object {pool:#x}, field +{off:#x} = {q:#x}: the pointer is {:#x} into it",
                    p - q
                ));
                let words: Vec<String> = obj.chunks_exact(8).map(|w| format!("{:x}", u64::from_le_bytes([w[0], w[1], w[2], w[3], w[4], w[5], w[6], w[7]]))).collect();
                log.say(format!("  object words: {}", words.join(" ")));
            }
        }
    }
    log.say(format!(
        "poolof +{global:#x} (points to {p:#x}): {} makers of pools, {pools} pools looked at, {found} fields hold it, {:.1} s",
        makers.len(),
        began.elapsed().as_secs_f32()
    ));
}

/// Starts the probe (when `VICTORY_MP_CODEPROBE` is on).
pub(crate) fn start(base: usize) {
    let Ok(setting) = std::env::var("VICTORY_MP_CODEPROBE") else { return };
    let setting = setting.trim().to_owned();
    if base == 0 || setting.is_empty() || setting == "0" {
        return;
    }
    let path = if setting == "1" {
        let Some(local) = std::env::var_os("LOCALAPPDATA") else { return };
        std::path::PathBuf::from(local).join("revictory").join("codeprobe.txt")
    } else {
        std::path::PathBuf::from(&setting)
    };
    let _ = std::thread::Builder::new().name("victory-mp-code".into()).spawn(move || watch(base, &path));
}

fn watch(base: usize, path: &std::path::Path) {
    // The game has to have mapped and started.
    std::thread::sleep(Duration::from_secs(5));
    let Some(img) = Image::load(base) else {
        tracing::warn!("mp code: the image's headers could not be read");
        return;
    };
    tracing::info!(
        sections = img.sections.len(),
        functions = img.funcs.len(),
        file = %path.display(),
        "mp code: ready; the questions are the lines of the file (xref, fn, dis, strings, rtti), read again when it changes"
    );
    let mut seen = None;
    let mut run = 0u32;
    loop {
        std::thread::sleep(Duration::from_secs(2));
        let modified = std::fs::metadata(path).and_then(|m| m.modified()).ok();
        if modified.is_none() || modified == seen {
            continue;
        }
        seen = modified;
        let Ok(text) = std::fs::read_to_string(path) else { continue };
        let queries = parse_queries(&text);
        run += 1;
        let began = Instant::now();
        tracing::info!(run, questions = queries.len(), "mp code: asked");
        run_queries(&img, &queries, &mut Log { lines: 0 });
        tracing::info!(run, secs = began.elapsed().as_secs_f32(), "mp code: answered");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `mov [rip+disp], rax; mov rbx, [rip+disp]; lea rcx, [rip+disp]; call rel; jmp rel; ret`,
    /// at image offset 0x1000, aimed at 0x5000 (data) and 0x2000 (code).
    fn code() -> Vec<u8> {
        let mut c = Vec::new();
        let at = |c: &Vec<u8>, len: usize| 0x1000 + c.len() as u32 + len as u32;
        // 48 89 05 disp32: mov [rip+disp32], rax (7 bytes)
        let next = at(&c, 7);
        c.extend([0x48, 0x89, 0x05]);
        c.extend((0x5000u32.wrapping_sub(next)).to_le_bytes());
        // 48 8b 1d disp32: mov rbx, [rip+disp32] (7)
        let next = at(&c, 7);
        c.extend([0x48, 0x8b, 0x1d]);
        c.extend((0x5000u32.wrapping_sub(next)).to_le_bytes());
        // 48 8d 0d disp32: lea rcx, [rip+disp32] (7)
        let next = at(&c, 7);
        c.extend([0x48, 0x8d, 0x0d]);
        c.extend((0x5000u32.wrapping_sub(next)).to_le_bytes());
        // e8 rel32: call (5)
        let next = at(&c, 5);
        c.push(0xe8);
        c.extend((0x2000u32.wrapping_sub(next)).to_le_bytes());
        // e9 rel32: jmp (5)
        let next = at(&c, 5);
        c.push(0xe9);
        c.extend((0x2000u32.wrapping_sub(next)).to_le_bytes());
        // 48 b8 imm64: mov rax, imm64 (10); c3: ret
        c.extend([0x48, 0xb8]);
        c.extend(0x1d27_91ce_e56c_976bu64.to_le_bytes());
        c.push(0xc3);
        c
    }

    #[test]
    fn references_are_found_with_what_they_do() {
        let targets: HashSet<u32> = [0x5000, 0x2000].into_iter().collect();
        let mut hits = Vec::new();
        sweep_bytes(&code(), 0x1000, &targets, true, &mut hits);
        let kinds: Vec<(u32, u32, Kind)> = hits.iter().map(|h| (h.from, h.to, h.kind)).collect();
        assert_eq!(
            kinds,
            [
                (0x1000, 0x5000, Kind::Write),
                (0x1007, 0x5000, Kind::Read),
                (0x100e, 0x5000, Kind::Lea),
                (0x1015, 0x2000, Kind::Call),
                (0x101a, 0x2000, Kind::Jump),
            ]
        );
        // Nothing for an address nothing refers to.
        let mut none = Vec::new();
        sweep_bytes(&code(), 0x1000, &[0x7000].into_iter().collect(), true, &mut none);
        assert!(none.is_empty());
    }

    #[test]
    fn a_function_is_summarised() {
        let s = summarize(&code(), 0x1000);
        assert_eq!(s.instructions, 7);
        assert_eq!(s.calls, [0x2000]);
        assert_eq!(s.reads, [0x5000]);
        assert_eq!(s.writes, [0x5000]);
        assert_eq!(s.constants, [0x1d27_91ce_e56c_976b]);
    }

    #[test]
    fn a_listing_is_short_and_in_image_offsets() {
        let l = disassemble(&code(), 0x1000, 3);
        assert_eq!(l.len(), 3);
        assert!(l[0].starts_with("+0x1000  mov ") && l[0].contains("0x5000"), "{}", l[0]);
        assert!(disassemble(&vec![0x90; 4000], 0, 1000).len() <= DIS_MAX);
    }

    #[test]
    fn the_headers_give_sections_and_the_unwind_table() {
        let mut h = vec![0u8; 0x400];
        h[..2].copy_from_slice(b"MZ");
        h[0x3c..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        h[0x80..0x84].copy_from_slice(b"PE\0\0");
        h[0x86..0x88].copy_from_slice(&2u16.to_le_bytes()); // sections
        h[0x94..0x96].copy_from_slice(&0xf0u16.to_le_bytes()); // optional header size
        h[0x98..0x9a].copy_from_slice(&0x20bu16.to_le_bytes());
        let dir = 0x98 + 0x70 + 24;
        h[dir..dir + 4].copy_from_slice(&0x9000u32.to_le_bytes());
        h[dir + 4..dir + 8].copy_from_slice(&0x240u32.to_le_bytes());
        let first = 0x98 + 0xf0;
        for (i, (rva, size, flags)) in [(0x1000u32, 0x5000u32, 0x6000_0020u32), (0x6000, 0x2000, 0xc000_0040)].into_iter().enumerate() {
            let s = first + i * 40;
            h[s + 8..s + 12].copy_from_slice(&size.to_le_bytes());
            h[s + 12..s + 16].copy_from_slice(&rva.to_le_bytes());
            h[s + 36..s + 40].copy_from_slice(&flags.to_le_bytes());
        }
        let (sections, exc) = parse_headers(&h).unwrap();
        assert_eq!(exc, (0x9000, 0x240));
        assert_eq!(sections, [Section { rva: 0x1000, size: 0x5000, exec: true }, Section { rva: 0x6000, size: 0x2000, exec: false }]);
        assert!(parse_headers(&h[..0x50]).is_none());
        assert!(parse_headers(&[0u8; 0x400]).is_none());
    }

    #[test]
    fn a_function_is_found_by_its_range() {
        let img = Image { base: 0, sections: Vec::new(), funcs: vec![(0x100, 0x180), (0x180, 0x200), (0x400, 0x480)] };
        assert_eq!(img.function_of(0x100), Some((0x100, 0x180)));
        assert_eq!(img.function_of(0x1ff), Some((0x180, 0x200)));
        assert_eq!(img.function_of(0x300), None, "between functions");
        assert_eq!(img.function_of(0x50), None, "before the first");
        assert_eq!(fmt_fn(&img, 0x190), "+0x190 (fn +0x180+0x10)");
    }

    #[test]
    fn a_pools_storage_is_found_by_the_pointer_it_holds() {
        let mut obj = vec![0u8; 0x40];
        for (i, v) in [0x1111u64, 0x7000_0000_1000, 0x7000_0010_0000, 0, 0x7000_0000_2008, 0, 0, 0].into_iter().enumerate() {
            obj[i * 8..i * 8 + 8].copy_from_slice(&v.to_le_bytes());
        }
        let ok = |q: usize| q > 0x1_0000 && q % 8 == 0;
        // A pointer 0x2f8 into the first storage block; the others are above it or too far.
        let got = storage_holding(&obj, 0x7000_0000_12f8, 0x400_0000, &ok);
        assert_eq!(got, [(8, 0x7000_0000_1000)]);
        let far = storage_holding(&obj, 0x7000_0000_12f8, 0x100, &ok);
        assert!(far.is_empty());
    }

    #[test]
    fn the_questions_are_read_from_lines() {
        let q = parse_queries("# comment\nxref 0xab56e38 +7920b0\npoolof 0xab56e38\nfn 0x7920b0\ndis 3011d30 40\nstrings  Ped  Pool \nrtti CPed\nnonsense 1\nxref zz\n");
        assert_eq!(
            q,
            [
                Query::Xref(vec![0xab5_6e38, 0x79_20b0]),
                Query::PoolOf(0xab5_6e38, 0x16c_be00),
                Query::Function(0x79_20b0),
                Query::Dis(0x301_1d30, 40),
                Query::Strings("Ped Pool".into()),
                Query::Rtti("CPed".into()),
            ]
        );
    }

    #[test]
    fn vtof_and_peek_are_read_from_lines() {
        assert_eq!(parse_queries("vtof 0xab56e38
peek 0xab56e38 40 128
peek ab56e38"), [Query::VtableOf(0xab5_6e38), Query::Peek(0xab5_6e38, 0x40, 128), Query::Peek(0xab5_6e38, 0, 64)]);
    }

    #[test]
    fn slots_is_read_from_lines() {
        assert_eq!(parse_queries("slots 0xabb6918 6 64
slots abb6918"), [Query::Slots(0xabb_6918, 6, 64), Query::Slots(0xabb_6918, 4, 64)]);
    }

    #[test]
    fn bytes_is_read_from_lines() {
        assert_eq!(parse_queries("bytes 0xdc3fb0 5f30e0 zz"), [Query::Bytes(vec![0xdc_3fb0, 0x5f_30e0])]);
    }

    #[test]
    fn strings_are_found_ignoring_case() {
        let hay = b"\0\0.?AVCPedFactory@@\0\0other\0";
        let at = find_ci(hay, b"pedf");
        assert_eq!(at.len(), 1);
        assert_eq!(string_round(hay, at[0]).1, ".?AVCPedFactory@@");
    }
}
