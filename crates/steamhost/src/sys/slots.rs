//! Which methods sit behind the slot numbers in `engine`, read from Valve's
//! `linux64/steamclient.so` as a file. Nothing of it is loaded or run.
//!
//! Every method of an `IClient…Map` class passes the name of its interface and
//! its own to the IPC code, so the code behind a slot says which method it is.
//! The exports with fixed names (`Steam_LogOn`…) call through the same tables,
//! which gives the slots of the engine itself. A file where any of this isn't
//! exactly as expected is refused.
//!
//! shortcut: the names are compared, not the arguments a method takes. If
//! Valve changes those under the same name, compare them here as well.

use super::{ENGINE_CLASS, FRIENDS_CLASS, USER_CLASS, UTILS_CLASS};
use crate::engine::{friends, layout, user, utils};
use std::collections::HashMap;

/// Class, interface name and the methods `engine` calls on it.
const METHODS: &[(&str, &str, &[(usize, &str)])] = &[
    (
        USER_CLASS,
        "IClientUser",
        &[
            (user::LOG_ON, "LogOn"),
            (user::LOG_OFF, "LogOff"),
            (user::B_LOGGED_ON, "BLoggedOn"),
            (user::GET_LOGON_STATE, "GetLogonState"),
            (user::SET_LOGIN_TOKEN, "SetLoginToken"),
        ],
    ),
    (FRIENDS_CLASS, "IClientFriends", &[(friends::GET_PERSONA_STATE, "GetPersonaState"), (friends::SET_PERSONA_STATE, "SetPersonaState")]),
    (UTILS_CLASS, "IClientUtils", &[(utils::SET_CURRENT_UI_MODE, "SetCurrentUIMode"), (utils::GET_CURRENT_UI_MODE, "GetCurrentUIMode")]),
];

/// Do all the slots `engine` uses hold the methods it means? The error says
/// what is missing or different.
pub fn check(file: &[u8]) -> Result<(), String> {
    let image = Image::parse(file).ok_or("not a 64-bit x86 library this check can read")?;

    let mut call_result = None;
    for (class, interface, methods) in METHODS {
        let names = image.method_names(class, interface)?;
        let slot_of = |name: &str| {
            let mut slots = (0..names.len()).filter(|&i| names[i] == name);
            slots.next().filter(|_| slots.next().is_none())
        };
        for (slot, name) in *methods {
            if slot_of(name) != Some(*slot) {
                return Err(format!("{interface}::{name} isn't slot {slot}, which is {:?}", names.get(*slot)));
            }
        }
        if *class == UTILS_CLASS {
            call_result = slot_of("GetAPICallResult");
        }
    }

    // The engine's own methods: what the exports named after them call.
    let through = |export: &str, slots: &[usize]| {
        let called = image.table_calls(export).ok_or_else(|| format!("{export} can't be read"))?;
        if called.get(..slots.len()).is_some_and(|c| c.iter().zip(slots).all(|(offset, slot)| *offset == i32::try_from(slot * 8).ok())) {
            return Ok(());
        }
        Err(format!("{export} calls through the offsets {called:?}, expected the slots {slots:?}"))
    };
    through("Steam_CreateSteamPipe", &[layout::CREATE_STEAM_PIPE])?;
    through("Steam_CreateGlobalUser", &[layout::CREATE_GLOBAL_USER])?;
    through("Steam_LogOn", &[user::GETTER, user::LOG_ON])?;
    through("Steam_LogOff", &[user::GETTER, user::LOG_OFF])?;
    through("Steam_BLoggedOn", &[user::GETTER, user::B_LOGGED_ON])?;
    through("Steam_GetAPICallResult", &[utils::GETTER, call_result.ok_or("no single IClientUtils::GetAPICallResult")?])?;

    let engine = image.vtable(ENGINE_CLASS)?;
    let slot = |n: usize| image.pointers.get(&(engine + 8 * n as u64)).copied().ok_or_else(|| format!("{ENGINE_CLASS} has no slot {n}"));
    if !image.strings(slot(layout::CREATE_GLOBAL_USER)?).is_some_and(|s| s.contains(&"CSteamClient::CreateGlobalUser")) {
        return Err(format!("{ENGINE_CLASS} slot {} isn't CreateGlobalUser", layout::CREATE_GLOBAL_USER));
    }
    // No export uses the getter of the friends interface. It has to be the
    // same look-up as the user's, with another field returned. Which interface
    // that is, `engine` reads from the object it gets.
    if !image.differ_in_one_field(slot(user::GETTER)?, slot(friends::GETTER)?).unwrap_or(false) {
        return Err(format!("{ENGINE_CLASS} slot {} isn't a getter like slot {}", friends::GETTER, user::GETTER));
    }
    Ok(())
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

fn u64_at(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(at..at.checked_add(8)?)?.try_into().ok()?))
}

struct Segment<'a> {
    address: u64,
    data: &'a [u8],
    executable: bool,
}

struct Image<'a> {
    segments: Vec<Segment<'a>>,
    /// Address of the table that finds a function's unwind data.
    eh_frame_hdr: u64,
    /// Where the loader writes a pointer into this file, and to what.
    pointers: HashMap<u64, u64>,
    /// Address and size of the exported functions.
    exports: HashMap<&'a [u8], (u64, u64)>,
}

impl<'a> Image<'a> {
    fn parse(file: &'a [u8]) -> Option<Self> {
        const X86_64: [u8; 2] = [62, 0];
        const PT_LOAD: u32 = 1;
        const PT_GNU_EH_FRAME: u32 = 0x6474_e550;
        const SHT_RELA: u32 = 4;
        const SHT_DYNSYM: u32 = 11;
        const R_X86_64_RELATIVE: u64 = 8;
        // 64-bit, little endian.
        if file.get(..6)? != b"\x7fELF\x02\x01" || file.get(18..20)? != X86_64 {
            return None;
        }
        let part = |offset: u64, size: u64| file.get(usize::try_from(offset).ok()?..usize::try_from(offset.checked_add(size)?).ok()?);
        // Program and section headers: offset, count, size of one.
        let headers = |offset: usize, count: usize, size: usize| {
            let n = u32_at(file, count)? as usize & 0xffff;
            let start = usize::try_from(u64_at(file, offset)?).ok()?;
            Some(file.get(start..start.checked_add(n * size)?)?.chunks_exact(size))
        };
        let mut image = Image { segments: Vec::new(), eh_frame_hdr: 0, pointers: HashMap::new(), exports: HashMap::new() };
        for h in headers(32, 56, 56)? {
            let address = u64_at(h, 16)?;
            match u32_at(h, 0)? {
                PT_LOAD => image.segments.push(Segment { address, data: part(u64_at(h, 8)?, u64_at(h, 32)?)?, executable: u32_at(h, 4)? & 1 != 0 }),
                PT_GNU_EH_FRAME => image.eh_frame_hdr = address,
                _ => {}
            }
        }
        let sections: Vec<&[u8]> = headers(40, 60, 64)?.collect();
        let data = |s: &[u8]| part(u64_at(s, 24)?, u64_at(s, 32)?);
        for s in &sections {
            match u32_at(s, 4)? {
                SHT_RELA => {
                    for r in data(s)?.chunks_exact(24) {
                        if u64_at(r, 8)? & 0xffff_ffff == R_X86_64_RELATIVE {
                            image.pointers.insert(u64_at(r, 0)?, u64_at(r, 16)?);
                        }
                    }
                }
                SHT_DYNSYM => {
                    let names = data(sections.get(u32_at(s, 40)? as usize)?)?;
                    for y in data(s)?.chunks_exact(24) {
                        let name = names.get(u32_at(y, 0)? as usize..)?.split(|b| *b == 0).next()?;
                        image.exports.insert(name, (u64_at(y, 8)?, u64_at(y, 16)?));
                    }
                }
                _ => {}
            }
        }
        Some(image)
    }

    /// The bytes from `address` to the end of its segment.
    fn at(&self, address: u64) -> Option<&'a [u8]> {
        self.segments.iter().find_map(|s| s.data.get(usize::try_from(address.checked_sub(s.address)?).ok()?..).filter(|d| !d.is_empty()))
    }

    fn is_code(&self, address: u64) -> bool {
        self.segments.iter().any(|s| s.executable && address.checked_sub(s.address).is_some_and(|n| n < s.data.len() as u64))
    }

    /// The printable text at `address`, up to its NUL.
    fn text(&self, address: u64) -> Option<&'a str> {
        let text = self.at(address)?.split(|b| *b == 0).next()?;
        std::str::from_utf8(text).ok().filter(|t| !t.is_empty() && t.bytes().all(|b| (b' '..=b'~').contains(&b)))
    }

    /// Address of slot 0 of the class with this RTTI name, if it is the only
    /// table that begins an object of the class.
    fn vtable(&self, class: &str) -> Result<u64, String> {
        let name = [class.as_bytes(), b"\0"].concat();
        // A type_info is a vtable pointer and the name; a vtable is the offset
        // to the object (0), the type_info and the slots.
        let infos: Vec<u64> = self.pointers.iter().filter(|(_, to)| self.at(**to).is_some_and(|b| b.starts_with(&name))).map(|(at, _)| at.wrapping_sub(8)).collect();
        let is_table = |info: u64| {
            let top = info.wrapping_sub(8);
            self.at(top).is_some_and(|b| b.starts_with(&[0; 8])) && !self.pointers.contains_key(&top) && self.pointers.contains_key(&info.wrapping_add(8))
        };
        let mut tables = self.pointers.iter().filter(|(at, to)| infos.contains(to) && is_table(**at)).map(|(at, _)| at + 8);
        match (tables.next(), tables.next()) {
            (Some(table), None) => Ok(table),
            (None, _) => Err(format!("no class {class}")),
            _ => Err(format!("more than one table for {class}")),
        }
    }

    /// The method name each slot of an `IClient…Map` class passes on. A slot
    /// that doesn't name exactly one method of `interface` has an empty name.
    fn method_names(&self, class: &str, interface: &str) -> Result<Vec<&'a str>, String> {
        let table = self.vtable(class)?;
        let mut names = Vec::new();
        while let Some(&method) = self.pointers.get(&(table + 8 * names.len() as u64)).filter(|m| self.is_code(**m)) {
            let strings = self.strings(method).ok_or_else(|| format!("{interface} slot {} can't be read", names.len()))?;
            // The interface comes first, then the method, maybe more than once.
            // Other texts in the function are messages, with spaces or dots.
            let mut words = strings.into_iter().filter(|s| s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'));
            let name = (words.next() == Some(interface)).then(|| words.next()).flatten().unwrap_or_default();
            names.push(if words.all(|w| w == name || w == interface) { name } else { "" });
        }
        Ok(names)
    }

    /// The code of the function that starts at `start`. Its length comes from
    /// the unwind table, which has every function.
    fn function(&self, start: u64) -> Option<&'a [u8]> {
        let header = self.at(self.eh_frame_hdr)?;
        // Version 1, a 32-bit count, and a sorted table of 32-bit offsets from
        // the header: function, unwind entry.
        if header.first()? != &1 || header.get(2..4)? != [0x03, 0x3b] {
            return None;
        }
        let table = header.get(12..)?.get(..(u32_at(header, 8)? as usize).checked_mul(8)?)?;
        let offset = |i: usize| self.eh_frame_hdr.checked_add_signed(u32_at(table, i)? as i32 as i64);
        let (mut low, mut high) = (0, table.len() / 8);
        while low < high {
            let mid = (low + high) / 2;
            if offset(mid * 8)? < start { low = mid + 1 } else { high = mid }
        }
        if offset(low * 8)? != start {
            return None;
        }
        // Length, common entry, then the function's start relative to that
        // field and its length.
        let entry = offset(low * 8 + 4)?;
        let unwind = self.at(entry)?;
        if (entry + 8).checked_add_signed(u32_at(unwind, 8)? as i32 as i64)? != start || !self.is_code(start) {
            return None;
        }
        self.at(start)?.get(..u32_at(unwind, 12)? as usize)
    }

    /// The texts whose address the function at `start` takes, in code order.
    fn strings(&self, start: u64) -> Option<Vec<&'a str>> {
        let code = self.function(start)?;
        let targets = instructions(code)?.into_iter().filter(|i| i.op == LEA && i.operand == Operand::Relative).filter_map(|i| i.target(code, start));
        Some(targets.filter_map(|t| self.text(t)).collect())
    }

    /// The table offsets an exported function calls through, in code order.
    /// `None` among them: a call to an address from elsewhere.
    fn table_calls(&self, export: &str) -> Option<Vec<Option<i32>>> {
        let (start, size) = *self.exports.get(export.as_bytes())?;
        let code = self.function(start)?;
        if size != code.len() as u64 {
            return None;
        }
        let mut calls = Vec::new();
        // The offset each register was last loaded from.
        let mut loaded = [None; 16];
        for i in instructions(code)? {
            match (i.op, i.reg & 7) {
                (MOV_LOAD, _) => loaded[i.reg as usize] = if let Operand::Memory { offset, .. } = i.operand { Some(offset) } else { None },
                (GROUP_FF, 2 | 4) => {
                    match i.operand {
                        Operand::Memory { offset, .. } => calls.push(Some(offset)),
                        Operand::Register(r) => calls.push(loaded[r as usize]),
                        // An import.
                        Operand::Relative => {}
                        Operand::Other => calls.push(None),
                    }
                    loaded = [None; 16];
                }
                (CALL, _) => loaded = [None; 16],
                (LEA, _) => loaded[i.reg as usize] = None,
                (MOV_STORE, _) => {
                    if let Operand::Register(r) = i.operand {
                        loaded[r as usize] = None;
                    }
                }
                _ => {}
            }
        }
        Some(calls)
    }

    /// Do the functions at `a` and `b` do the same, but for one field of an
    /// object that they read at different offsets?
    fn differ_in_one_field(&self, a: u64, b: u64) -> Option<bool> {
        let (x, y) = (self.function(a)?, self.function(b)?);
        let (i, j) = (instructions(x)?, instructions(y)?);
        if a == b || x.len() != y.len() || i.len() != j.len() {
            return Some(false);
        }
        let mut fields = 0;
        for (p, q) in i.iter().zip(&j) {
            if (p.at, p.end, p.relative) != (q.at, q.end, q.relative) {
                return Some(false);
            }
            let same = match p.relative {
                // The same place in the file, or in its own function.
                Some(at) => {
                    let (s, t) = (p.target(x, a)?, q.target(y, b)?);
                    let own = s.checked_sub(a).is_some_and(|n| n < x.len() as u64) && t.checked_sub(b) == s.checked_sub(a);
                    x[p.at..at] == y[q.at..at] && x[at + 4..p.end] == y[at + 4..q.end] && (s == t || own)
                }
                None => x[p.at..p.end] == y[q.at..q.end],
            };
            if !same {
                match (p.operand, q.operand) {
                    (Operand::Memory { base: s, .. }, Operand::Memory { base: t, .. }) if (p.op, p.reg, s, x[p.at]) == (MOV_LOAD, q.reg, t, y[q.at]) && q.op == MOV_LOAD => fields += 1,
                    _ => return Some(false),
                }
            }
        }
        Some(fields == 1)
    }
}

const LEA: u16 = 0x8d;
const MOV_STORE: u16 = 0x89;
const MOV_LOAD: u16 = 0x8b;
const CALL: u16 = 0xe8;
const GROUP_FF: u16 = 0xff;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Operand {
    Register(u8),
    /// One base register and an offset.
    Memory { base: u8, offset: i32 },
    /// Relative to the next instruction.
    Relative,
    /// None, or memory with an index, a segment or no base.
    Other,
}

struct Instruction {
    /// Its first byte and the one after its last, in the function.
    at: usize,
    end: usize,
    /// Opcode, plus 0x0f00 for the two-byte ones.
    op: u16,
    /// The register (or the opcode's extension) of the ModRM byte.
    reg: u8,
    operand: Operand,
    /// Where its 32-bit offset to another place is: a jump, a call, or
    /// [`Operand::Relative`].
    relative: Option<usize>,
}

impl Instruction {
    /// The address that `relative` leads to, for a function at `start`.
    fn target(&self, code: &[u8], start: u64) -> Option<u64> {
        (start + self.end as u64).checked_add_signed(u32_at(code, self.relative?)? as i32 as i64)
    }
}

/// Every instruction of a function. `None` if one isn't known or the last one
/// doesn't end where the function does.
fn instructions(code: &[u8]) -> Option<Vec<Instruction>> {
    let mut all = Vec::new();
    let mut at = 0;
    while at < code.len() {
        let i = instruction(code, at)?;
        at = i.end;
        all.push(i);
    }
    (at == code.len()).then_some(all)
}

/// The instruction at `at`: only what tells its length, and its operand.
fn instruction(code: &[u8], at: usize) -> Option<Instruction> {
    let byte = |p: usize| code.get(p).copied();
    let mut p = at;
    // `plain`: no segment or short address that would change what an operand means.
    let (mut wide16, mut plain, mut rex) = (false, true, 0);
    loop {
        match byte(p)? {
            0x66 => wide16 = true,
            0x64 | 0x65 | 0x67 => plain = false,
            0x2e | 0x36 | 0x3e | 0x26 | 0xf0 | 0xf2 | 0xf3 => {}
            _ => break,
        }
        p += 1;
    }
    if byte(p)? & 0xf0 == 0x40 {
        rex = byte(p)?;
        p += 1;
    }
    // 0: one-byte opcodes, 1: after 0f, 2: after 0f 38, 3: after 0f 3a.
    let mut map = 0;
    match byte(p)? {
        0x0f => {
            map = match byte(p + 1)? {
                0x38 => 2,
                0x3a => 3,
                _ => 1,
            };
            p += if map == 1 { 1 } else { 2 };
        }
        // VEX prefixes hold the inverted REX bits and the map.
        0xc5 => {
            rex = (!byte(p + 1)? >> 5) & 4;
            map = 1;
            p += 2;
        }
        0xc4 => {
            rex = !byte(p + 1)? >> 5;
            map = Some(byte(p + 1)? & 0x1f).filter(|m| (1..=3).contains(m))?;
            p += 3;
        }
        _ => {}
    }
    let op = byte(p)?;
    p += 1;
    // Size of a 32-bit immediate, which 66 makes 16-bit.
    let full = if wide16 && rex & 8 == 0 { 2 } else { 4 };
    let extension = byte(p).unwrap_or(0) >> 3 & 7;
    let (modrm, immediate, jump) = match (map, op) {
        (0, 0x00..=0x3f) => match op & 7 {
            0..=3 => (true, 0, false),
            4 => (false, 1, false),
            5 => (false, full, false),
            _ => return None,
        },
        (0, 0x50..=0x5f | 0x6c..=0x6f | 0x90..=0x99 | 0x9b..=0x9f | 0xa4..=0xa7 | 0xaa..=0xaf | 0xc3 | 0xc9 | 0xcc | 0xf4 | 0xf5 | 0xf8..=0xfd) => (false, 0, false),
        (0, 0x63 | 0x84..=0x8f | 0xd0..=0xd3 | 0xd8..=0xdf | 0xfe | 0xff) => (true, 0, false),
        (0, 0x68 | 0xa9) => (false, full, false),
        (0, 0x69 | 0x81 | 0xc7) => (true, full, false),
        (0, 0x6a | 0x70..=0x7f | 0xa8 | 0xb0..=0xb7 | 0xcd | 0xe0..=0xe3 | 0xeb) => (false, 1, false),
        (0, 0x6b | 0x80 | 0x83 | 0xc0 | 0xc1 | 0xc6) => (true, 1, false),
        (0, 0xb8..=0xbf) => (false, if rex & 8 != 0 { 8 } else { full }, false),
        (0, 0xc2) => (false, 2, false),
        (0, 0xe8 | 0xe9) => (false, 4, true),
        (0, 0xf6) => (true, if extension < 2 { 1 } else { 0 }, false),
        (0, 0xf7) => (true, if extension < 2 { full } else { 0 }, false),
        (1, 0x05 | 0x0b | 0x31 | 0x77 | 0xa2 | 0xc8..=0xcf) => (false, 0, false),
        (1, 0x80..=0x8f) => (false, 4, true),
        (1, 0x70..=0x73 | 0xa4 | 0xac | 0xba | 0xc2 | 0xc4..=0xc6) => (true, 1, false),
        (1, 0x01 | 0x0d | 0x10..=0x1f | 0x28..=0x2f | 0x40..=0x6f | 0x74..=0x76 | 0x78..=0x7f | 0x90..=0x9f | 0xa3 | 0xa5 | 0xab | 0xad..=0xaf | 0xb0..=0xb9 | 0xbb..=0xc1 | 0xc3 | 0xc7 | 0xd0..=0xff) => (true, 0, false),
        (2, _) => (true, 0, false),
        (3, _) => (true, 1, false),
        _ => return None,
    };
    let mut i = Instruction { at, end: 0, op: op as u16 | [0, 0x0f00, 0x3800, 0x3a00][map as usize], reg: 0, operand: Operand::Other, relative: None };
    if modrm {
        let m = byte(p)?;
        p += 1;
        i.reg = (m >> 3 & 7) | (rex & 4) << 1;
        let rm = (m & 7) | (rex & 1) << 3;
        let offset = |p: usize, size: usize| if size == 1 { byte(p).map(|b| b as i8 as i32) } else { u32_at(code, p).map(|v| v as i32) };
        let size = [0, 1, 4, 0][(m >> 6) as usize];
        if m >> 6 == 3 {
            i.operand = Operand::Register(rm);
        } else if m & 0xc7 == 5 {
            i.relative = Some(p);
            i.operand = Operand::Relative;
            p += 4;
        } else {
            let mut base = Some(rm);
            let mut size = size;
            if m & 7 == 4 {
                let sib = byte(p)?;
                p += 1;
                // An index register, or no base.
                let (index, no_base) = (sib >> 3 & 7 | (rex & 2) << 2, sib & 7 == 5 && m >> 6 == 0);
                base = (index == 4 && !no_base).then_some(sib & 7 | (rex & 1) << 3);
                if no_base {
                    size = 4;
                }
            }
            let value = if size == 0 { 0 } else { offset(p, size)? };
            if let Some(base) = base.filter(|_| plain) {
                i.operand = Operand::Memory { base, offset: value };
            }
            p += size;
        }
    }
    if jump {
        i.relative = Some(p);
    }
    i.end = p + immediate;
    (i.end <= code.len() && i.end - at <= 15).then_some(i)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An invented library with what the check looks at. Its one segment is
    /// the whole file at address 0, so an address is a place in the file.
    #[derive(Default)]
    struct Library {
        file: Vec<u8>,
        pointers: Vec<(u64, u64)>,
        /// Start and length.
        functions: Vec<(u64, u64)>,
        exports: Vec<(&'static str, u64, u64)>,
    }

    fn words(words: &[u64]) -> Vec<u8> {
        words.iter().flat_map(|w| w.to_le_bytes()).collect()
    }

    impl Library {
        fn add(&mut self, bytes: &[u8]) -> u64 {
            self.file.resize(self.file.len().next_multiple_of(8), 0xcc);
            self.file.extend_from_slice(bytes);
            (self.file.len() - bytes.len()) as u64
        }

        fn text(&mut self, text: &str) -> u64 {
            self.add(&[text.as_bytes(), b"\0"].concat())
        }

        /// A function of parts of code, each followed by the 32-bit offset to
        /// a target, and `end`.
        fn function(&mut self, parts: &[(&[u8], u64)], end: &[u8]) -> u64 {
            let start = self.add(&[]);
            for (code, target) in parts {
                self.file.extend_from_slice(code);
                let next = self.file.len() as i64 + 4;
                self.file.extend(((*target as i64 - next) as i32).to_le_bytes());
            }
            self.file.extend_from_slice(end);
            self.functions.push((start, self.file.len() as u64 - start));
            start
        }

        /// Passes its names on, like the wrapper of an IPC call:
        /// push rbx; lea rcx, [interface]; lea r8, [method]; pop rbx; ret.
        fn wrapper(&mut self, interface: u64, method: &str) -> u64 {
            let method = self.text(method);
            self.function(&[(&[0x53, 0x48, 0x8d, 0x0d], interface), (&[0x4c, 0x8d, 0x05], method)], &[0x5b, 0xc3])
        }

        /// lea rdx, [a lock]; mov rax, [rdi+field]; ret.
        fn getter(&mut self, lock: u64, field: u8) -> u64 {
            self.function(&[(&[0x48, 0x8d, 0x15], lock)], &[0x48, 0x8b, 0x47, field, 0xc3])
        }

        /// Calls through the slots one after the other.
        fn export(&mut self, name: &'static str, slots: &[usize]) {
            let mut code = Vec::new();
            let (last, first) = slots.split_last().unwrap();
            for slot in first {
                // mov rax, [rax]; call [rax+slot]
                code.extend([0x48, 0x8b, 0x00, 0xff, 0x90]);
                code.extend((*slot as u32 * 8).to_le_bytes());
            }
            // mov rax, [rax]; mov rax, [rax+slot]; jmp rax
            code.extend([0x48, 0x8b, 0x00, 0x48, 0x8b, 0x80]);
            code.extend((*last as u32 * 8).to_le_bytes());
            code.extend([0xff, 0xe0]);
            let start = self.function(&[], &code);
            self.exports.push((name, start, code.len() as u64));
        }

        fn class(&mut self, name: &str, methods: &[u64]) {
            let name = self.text(name);
            let info = self.add(&[0; 16]);
            let table = self.add(&vec![0; 16 + 8 * methods.len()]);
            self.pointers.extend([(info + 8, name), (table + 8, info)]);
            self.pointers.extend((2..).zip(methods).map(|(i, m)| (table + 8 * i, *m)));
        }

        /// The headers and the tables a linker makes.
        fn finish(mut self) -> Vec<u8> {
            self.functions.sort();
            let entries: Vec<(u64, u64)> = self.functions.clone().into_iter().map(|(start, len)| {
                let at = self.file.len().next_multiple_of(8) as i64;
                let offset = (start as i64 - at - 8) as i32;
                (start, self.add(&[&[0; 8][..], &offset.to_le_bytes(), &(len as u32).to_le_bytes()].concat()))
            }).collect();
            let unwind = self.add(&[1, 0x1b, 0x03, 0x3b, 0, 0, 0, 0]);
            self.file.extend((entries.len() as u32).to_le_bytes());
            self.file.extend(entries.iter().flat_map(|(start, at)| [start, at]).flat_map(|a| ((*a as i64 - unwind as i64) as i32).to_le_bytes()));

            let relocations: Vec<u8> = self.pointers.iter().flat_map(|(at, to)| words(&[*at, 8, *to])).collect();
            let (mut names, mut symbols) = (vec![0], Vec::new());
            for (name, start, len) in &self.exports {
                symbols.extend(words(&[names.len() as u64, *start, *len]));
                names.extend([name.as_bytes(), b"\0"].concat());
            }
            // Type, link to another section, data.
            let sections = [(4, 0, relocations), (11, 2, symbols), (3, 0, names)].map(|(kind, link, data)| (kind, link, self.add(&data), data.len() as u64));
            let table = self.add(&[]);
            for (kind, link, at, len) in sections {
                self.file.extend(words(&[kind << 32, 0, 0, at, len, link, 0, 0]));
            }
            let len = self.file.len() as u64;
            // The identification, a shared library for x86-64, its tables.
            self.file[..8].copy_from_slice(b"\x7fELF\x02\x01\x01\0");
            self.file[16..20].copy_from_slice(&[3, 0, 62, 0]);
            self.file[32..48].copy_from_slice(&words(&[64, table]));
            self.file[56..62].copy_from_slice(&[2, 0, 64, 0, 3, 0]);
            // One segment to read and execute, and where the unwind table is.
            self.file[64..120].copy_from_slice(&words(&[1 | 5 << 32, 0, 0, 0, len, len, 0]));
            self.file[120..176].copy_from_slice(&words(&[0x6474_e550 | 4 << 32, unwind, unwind, unwind, 12, 12, 0]));
            self.file
        }
    }

    /// What is in the slots of the invented library.
    struct Slots {
        /// Per class of [`METHODS`].
        methods: Vec<Vec<String>>,
        /// The engine's methods: the field that a getter returns, or the text
        /// that another method uses.
        engine: Vec<Result<u8, String>>,
        exports: Vec<(&'static str, Vec<usize>)>,
    }

    impl Slots {
        fn expected() -> Self {
            const CALL_RESULT: usize = 24;
            let mut methods: Vec<Vec<String>> = METHODS.iter().map(|(_, _, used)| {
                let mut names: Vec<String> = (0..60).map(|i| format!("Method{i}")).collect();
                for (slot, name) in *used {
                    names[*slot] = name.to_string();
                }
                names
            }).collect();
            methods[2][CALL_RESULT] = "GetAPICallResult".into();
            let mut engine: Vec<Result<u8, String>> = (0..20).map(|i| Err(format!("engine method {i}"))).collect();
            engine[layout::CREATE_GLOBAL_USER] = Err("CSteamClient::CreateGlobalUser".into());
            for (field, slot) in [user::GETTER, 9, friends::GETTER, utils::GETTER].into_iter().enumerate() {
                engine[slot] = Ok(8 * field as u8);
            }
            let exports = vec![
                ("Steam_CreateSteamPipe", vec![layout::CREATE_STEAM_PIPE]),
                ("Steam_CreateGlobalUser", vec![layout::CREATE_GLOBAL_USER]),
                ("Steam_LogOn", vec![user::GETTER, user::LOG_ON]),
                ("Steam_LogOff", vec![user::GETTER, user::LOG_OFF]),
                ("Steam_BLoggedOn", vec![user::GETTER, user::B_LOGGED_ON]),
                ("Steam_GetAPICallResult", vec![utils::GETTER, CALL_RESULT]),
            ];
            Slots { methods, engine, exports }
        }

        fn library(self) -> Vec<u8> {
            let mut lib = Library::default();
            lib.add(&[0; 64 + 2 * 56]);
            for ((class, interface, _), names) in METHODS.iter().zip(&self.methods) {
                let interface = lib.text(interface);
                let methods: Vec<u64> = names.iter().map(|name| lib.wrapper(interface, name)).collect();
                lib.class(class, &methods);
            }
            let lock = lib.add(&[0; 8]);
            let methods: Vec<u64> = self.engine.iter().map(|m| match m {
                Ok(field) => lib.getter(lock, *field),
                Err(text) => {
                    let text = lib.text(text);
                    // lea rax, [text]; ret
                    lib.function(&[(&[0x48, 0x8d, 0x05], text)], &[0xc3])
                }
            }).collect();
            lib.class(ENGINE_CLASS, &methods);
            for (name, slots) in &self.exports {
                lib.export(name, slots);
            }
            lib.finish()
        }
    }

    fn error(change: impl FnOnce(&mut Slots)) -> String {
        let mut slots = Slots::expected();
        change(&mut slots);
        check(&slots.library()).unwrap_err()
    }

    #[test]
    fn accepts_a_build_with_every_method_in_its_slot() {
        assert_eq!(check(&Slots::expected().library()), Ok(()));
        // Slots nobody calls may move.
        let mut moved = Slots::expected();
        moved.methods[0].swap(20, 21);
        moved.methods[0].push("Added".into());
        moved.engine.swap(5, 6);
        assert_eq!(check(&moved.library()), Ok(()));
    }

    #[test]
    fn refuses_a_build_with_two_methods_exchanged() {
        for (class, (_, interface, used)) in METHODS.iter().enumerate() {
            for (slot, name) in *used {
                assert!(error(|s| s.methods[class].swap(*slot, 40)).starts_with(&format!("{interface}::{name} isn't slot {slot}")));
            }
        }
        // The two that the friends part calls, with each other.
        assert!(error(|s| s.methods[1].swap(friends::GET_PERSONA_STATE, friends::SET_PERSONA_STATE)).contains("SetPersonaState"));
        // One more at the front moves all of them.
        assert!(error(|s| s.methods[0].insert(0, "First".into())).contains("LogOn"));
        // Two methods of the same name: which one is meant isn't clear.
        assert!(error(|s| s.methods[0][30] = "LogOn".into()).contains("LogOn"));
    }

    #[test]
    fn refuses_a_build_whose_engine_changed() {
        assert!(error(|s| s.engine.swap(layout::CREATE_GLOBAL_USER, 3)).contains("isn't CreateGlobalUser"));
        // A method that does something in the place of a getter.
        assert!(error(|s| s.engine.swap(friends::GETTER, 12)).contains("isn't a getter"));
        assert!(error(|s| s.engine.swap(user::GETTER, 12)).contains("isn't a getter"));
        // The exports show that the other slots moved.
        for (i, name) in ["Steam_CreateSteamPipe", "Steam_CreateGlobalUser", "Steam_LogOn", "Steam_LogOff", "Steam_BLoggedOn", "Steam_GetAPICallResult"].into_iter().enumerate() {
            assert!(error(|s| s.exports[i].1[0] += 1).starts_with(name));
            assert!(error(|s| drop(s.exports.remove(i))).starts_with(name));
        }
    }

    #[test]
    fn refuses_what_it_cannot_read() {
        let good = Slots::expected().library();
        for len in [0, 5, 64, 200, good.len() / 2, good.len() - 1] {
            assert!(check(&good[..len]).is_err(), "cut to {len} bytes");
        }
        // Not x86-64, and an instruction that isn't known in the first wrapper.
        for (find, put) in [(&b"\x7fELF"[..], 18), (&[0x53, 0x48, 0x8d, 0x0d][..], 0)] {
            let mut file = good.clone();
            let at = file.windows(find.len()).position(|w| w == find).unwrap();
            file[at + put] = 0x06;
            assert!(check(&file).is_err());
        }
        // No byte of the file makes it panic.
        for at in (0..good.len()).step_by(7) {
            let mut file = good.clone();
            file[at] ^= 0xff;
            let _ = check(&file);
        }
    }

    #[test]
    fn reads_the_length_and_the_operand_of_instructions() {
        use Operand::*;
        for (code, op, operand) in [
            (&[0x48, 0x8b, 0x40, 0x10][..], MOV_LOAD, Memory { base: 0, offset: 16 }), // mov rax, [rax+0x10]
            (&[0x49, 0x8b, 0x84, 0x24, 0xf0, 0, 0, 0], MOV_LOAD, Memory { base: 12, offset: 240 }), // mov rax, [r12+0xf0]
            (&[0x48, 0x8b, 0x5c, 0x06, 0x18], MOV_LOAD, Other), // mov rbx, [rsi+rax+0x18]
            (&[0x64, 0x48, 0x8b, 0x1c, 0x25, 0x28, 0, 0, 0], MOV_LOAD, Other), // mov rbx, fs:[0x28]
            (&[0x4c, 0x8d, 0x05, 1, 2, 3, 4], LEA, Relative), // lea r8, [rip+…]
            (&[0x41, 0xff, 0xd2], GROUP_FF, Register(10)), // call r10
            (&[0x48, 0xb8, 1, 2, 3, 4, 5, 6, 7, 8], 0xb8, Other), // mov rax, imm64
            (&[0x66, 0xc7, 0x45, 0xfe, 1, 0], 0xc7, Memory { base: 5, offset: -2 }), // mov word [rbp-2], 1
            (&[0xf7, 0xc2, 1, 0, 0, 0], 0xf7, Register(2)), // test edx, 1
            (&[0xf7, 0xda], 0xf7, Register(2)), // neg edx
            (&[0x0f, 0x84, 1, 0, 0, 0], 0x0f84, Other), // je
            (&[0x66, 0x0f, 0x1f, 0x44, 0, 0], 0x0f1f, Other), // nop word [rax+rax]
            (&[0xc5, 0xf8, 0x10, 0x07], 0x0f10, Memory { base: 7, offset: 0 }), // vmovups xmm0, [rdi]
            (&[0xc4, 0xe3, 0x79, 0x0f, 0xc1, 8], 0x3a0f, Register(1)), // vpalignr xmm0, xmm0, xmm1, 8
        ] {
            // Followed by a ret, so that a wrong length would show.
            let all = instructions(&[code, &[0xc3]].concat()).unwrap_or_else(|| panic!("{code:x?}"));
            assert_eq!((all.len(), all[0].end, all[0].op, all[0].operand), (2, code.len(), op, operand), "{code:x?}");
        }
        assert!(instructions(&[0x48, 0x8b]).is_none(), "cut off");
        assert!(instructions(&[0x62, 0xf1, 0x7c, 0x48, 0x10, 0x07]).is_none(), "AVX-512 isn't known");
    }
}
