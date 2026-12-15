//! Every shader parses and validates, with no GPU, put together as the app
//! builds it: its own file with the shared ones it uses (`common.wgsl`,
//! `lake.wgsl` and `segment.wgsl` before it, `sway.wgsl` after).

use std::collections::HashSet;

use naga::valid::{Capabilities, ValidationFlags, Validator};

#[test]
fn shaders_validate() {
    macro_rules! file {
        ($name:literal) => {
            ($name, include_str!(concat!("../shaders/", $name, ".wgsl")))
        };
    }
    let common = file!("common");
    let lake = file!("lake");
    let segment = file!("segment");
    let sway = file!("sway");
    // Each shader as its files, in order.
    let shaders = [
        vec![file!("bloom")],
        vec![file!("composite")],
        vec![lake, file!("lines"), sway],
        vec![lake, file!("occluder"), sway],
        vec![common],
        vec![common, lake, segment, file!("particles")],
        vec![common, file!("ice")],
        vec![common, lake, file!("readback")],
        vec![common, segment, file!("rustle")],
    ];
    // A new shader has to be added above.
    let used: HashSet<&str> = shaders.iter().flatten().map(|file| file.0).collect();
    let files = std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/shaders")).unwrap();
    assert_eq!(files.count(), used.len());

    for parts in shaders {
        // Named for its own file, the last that isn't `sway`.
        let name = parts.iter().rev().map(|p| p.0).find(|&n| n != "sway").unwrap_or_default();
        let source: String = parts.iter().map(|p| p.1).collect();
        let module = naga::front::wgsl::parse_str(&source)
            .unwrap_or_else(|e| panic!("{name}:\n{}", e.emit_to_string(&source)));
        Validator::new(ValidationFlags::all(), Capabilities::empty())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{name}: {e:?}"));
    }
}
