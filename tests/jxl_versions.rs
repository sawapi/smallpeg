//! The JPEG XL files of every release since 0.16.0 can be turned back into
//! their JPEGs. `tests/jxl` has one of each that came out different, named
//! after the JPEG and the first release that wrote it. Add a release's
//! files when it changes them; never replace any.
#![cfg(feature = "jxl")]

use std::fs;
use std::path::Path;

#[test]
fn files_of_earlier_releases_come_back() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/jxl");
    let mut count = 0;
    for entry in fs::read_dir(&dir).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        let Some(version) = name.strip_suffix(".jxl") else {
            continue;
        };
        let (jpeg, _) = version.split_once('-').unwrap();
        let want = fs::read(dir.join(jpeg).with_extension("jpg")).unwrap();
        let back = smallpeg::jxl_to_jpeg(&fs::read(dir.join(&name)).unwrap());
        assert!(back.as_ref() == Ok(&want), "{name}: {:?}", back.err());
        count += 1;
    }
    assert!(count >= 10, "{count} files");
}
