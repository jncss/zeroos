//! Executables of the programs, and JSON.

use crate::{
    Random,
    admin::json::{self, Object},
    elf,
    space::Access,
};

/// An executable with a segment of code at `0xC0000000`.
fn executable() -> Vec<u8> {
    let mut image = vec![0; 64 + 56];
    image[..7].copy_from_slice(b"\x7FELF\x02\x01\x01");
    let mut put = |place: usize, bytes: &[u8]| {
        image[place..place + bytes.len()].copy_from_slice(bytes);
    };
    put(16, &2u16.to_le_bytes());
    put(18, &183u16.to_le_bytes());
    put(24, &0xC000_0000u64.to_le_bytes());
    put(32, &64u64.to_le_bytes());
    put(54, &56u16.to_le_bytes());
    put(56, &1u16.to_le_bytes());
    put(64, &1u32.to_le_bytes());
    put(68, &5u32.to_le_bytes());
    put(72, &120u64.to_le_bytes());
    put(80, &0xC000_0000u64.to_le_bytes());
    put(96, &8u64.to_le_bytes());
    put(104, &4096u64.to_le_bytes());
    image.extend(*b"the code");
    image
}

#[test]
fn executables_are_read() {
    let image = executable();
    let program = elf::parse(&image).unwrap();
    assert_eq!(program.entry, 0xC000_0000);
    let segments: Vec<_> = program.segments().map(Option::unwrap).collect();
    assert_eq!(segments.len(), 1);
    assert_eq!((segments[0].start, segments[0].size), (0xC000_0000, 4096));
    assert_eq!(segments[0].data, b"the code");
    assert_eq!(segments[0].access, Access::Code);
}

#[test]
fn executables_tell_their_version() {
    const OWNER: [u8; 8] = *b"ZeroOS\0\0";
    let version = |image: &[u8]| elf::parse(image).unwrap().version(&OWNER, 1);
    assert_eq!(version(&executable()), None);

    // With another header, of a note that is at the end.
    let old = executable();
    let (headers, code) = old.split_at(120);
    let mut image = headers.to_vec();
    image[56] = 2;
    image[72] += 56;
    let mut header = [0; 56];
    header[0] = 4;
    header[8] = 184;
    header[32] = 24;
    image.extend(header);
    image.extend(code);
    for number in [8u32, 4, 1] {
        image.extend(number.to_le_bytes());
    }
    image.extend(OWNER);
    image.extend(7u32.to_le_bytes());
    assert_eq!(version(&image), Some(7));
    assert_eq!(elf::parse(&image).unwrap().segments().count(), 1);
    // That of somebody else, another type and one that is cut.
    for place in [196, 192] {
        let mut other = image.clone();
        other[place] += 1;
        assert_eq!(version(&other), None);
    }
    assert_eq!(version(&image[..image.len() - 1]), None);
}

#[test]
fn wrong_executables_do_not_break_the_kernel() {
    let image = executable();
    for size in 0..image.len() {
        let program = elf::parse(&image[..size]);
        let is_whole = |program: elf::Program| program.segments().all(|part| part.is_some());
        assert!(!program.is_some_and(is_whole), "{size}");
    }
    // Something that can be written and executed.
    let mut both = image.clone();
    both[68] = 3;
    assert!(
        elf::parse(&both)
            .unwrap()
            .segments()
            .any(|part| part.is_none())
    );
    // It must not panic, whatever the file has.
    let mut random = Random::new(3);
    for _ in 0..50_000 {
        let mut image = image.clone();
        for _ in 0..1 + random.below(6) {
            let place = random.below(120);
            image[place] = [0, 0xFF, random.next() as u8][random.below(3)];
        }
        if let Some(program) = elf::parse(&image) {
            program.segments().for_each(drop);
        }
    }
}

#[test]
fn json_is_well_written() {
    let object = Object::new()
        .text("name", "a \"b\" \\ \n à")
        .number("size", 5)
        .option("none", None::<u32>)
        .raw(
            "list",
            &json::list(["1", "2"].map(String::from).into_iter()),
        )
        .end();
    let expected = r#"{"name":"a \"b\" \\ \u000a à","size":5,"none":null,"list":[1,2]}"#;
    assert_eq!(object, expected);
    assert_eq!(json::list([].into_iter()), "[]");
    assert_eq!(Object::new().end(), "{}");
}
