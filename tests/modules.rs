mod common;
#[path = "common/native.rs"]
pub mod native;

use common::TempDir;
use rakitc::{compile, compile_file};
use std::fs;
use std::process::Command;

// Invoke the compiler from the parent directory to catch accidental use of
// the working directory or the importing module's directory as a search path.
fn project(files: &[(&str, &str)]) -> TempDir {
    let dir = TempDir::new();
    for (name, source) in files {
        let path = dir.0.join("app").join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, source).unwrap();
    }
    dir
}

fn check_error(files: &[(&str, &str)], expected: &str) {
    let dir = project(files);
    let error = compile_file(dir.0.join("app/main.rakit")).unwrap_err();
    assert!(error.contains(expected), "expected {expected:?} in {error}");
}

fn run(dir: &TempDir, expected: &str) {
    if !native::can_run_native() {
        return;
    }
    let build = Command::new(env!("CARGO_BIN_EXE_rakitc"))
        .current_dir(&dir.0)
        .args(["app/main.rakit", "-o", "program"])
        .output()
        .unwrap();
    assert!(build.status.success(), "{build:?}");
    let output = Command::new(dir.0.join("program")).output().unwrap();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, expected.as_bytes());
    assert!(output.stderr.is_empty());
}

#[test]
fn shared_imports_keep_one_type_identity_and_distinct_private_helpers() {
    let dir = project(&[
        (
            "model.rakit",
            "
            pub packed struct Item { tag: u8, value: i32 }
            pub const SIZE: i32 = size_of(Item)
            pub fn read(x: &Item) -> i32 { return x.value }
        ",
        ),
        (
            "ops/a.rakit",
            "
            import model as shared
            const STEP: i32 = shared.SIZE
            fn helper() -> i32 { return STEP }
            pub fn apply(x: &mut shared.Item) -> i32 {
                x.value = x.value + helper()
                return 0
            }
        ",
        ),
        (
            "ops/b.rakit",
            "
            import model
            const STEP: i32 = 3
            fn helper() -> i32 { return STEP }
            pub fn apply(x: &model.Item) -> i32 { return model.read(x) * helper() }
        ",
        ),
        (
            "main.rakit",
            "
            import ops.a
            import ops.b as other;
            import model as data
            const START: i32 = offset_of(data.Item, value) + data.SIZE
            struct Item { value: i64 }
            fn main() -> i32 {
                var n: data.Item = data.Item { tag: 1, value: START }
                a.apply(&mut n)
                io.println(other.apply(&n))
                io.println(align_of(data.Item))
                io.println(size_of(Item))
                return 0
            }
        ",
        ),
    ]);
    let p = compile_file(dir.0.join("app/main.rakit")).unwrap();
    assert_eq!(
        p.layout().matches("model.Item (size 5, align 1)").count(),
        1
    );
    assert_eq!(p.ir().matches("fn model.read(").count(), 1);
    run(&dir, "33\n1\n8\n");
}

#[test]
fn imported_struct_arrays_keep_layout_and_identity_across_module_aliases() {
    let dir = project(&[
        (
            "model.rakit",
            "pub struct Sample { tag: u8, value: i32 }
             pub packed struct Packet { tag: u8, value: i32 }",
        ),
        (
            "codec/encode.rakit",
            "import model as types
             pub fn write(dst: &mut [types.Packet], src: &[types.Sample; 2]) -> i32 {
                 dst[0] = types.Packet { tag: src[1].tag, value: src[1].value }
                 dst[1].value = src[0].value
                 return dst.len
             }",
        ),
        (
            "codec/decode.rakit",
            "import model
             pub fn read(src: &[model.Packet; 3], dst: &mut [model.Sample]) -> i32 {
                 dst[0].value = src[1].value + src[2].value
                 return src[1].tag as i32
             }",
        ),
        (
            "main.rakit",
            "import codec.encode
             import codec.decode
             import model as data
             fn main() -> i32 {
                 var samples: [data.Sample; 2] = [
                     data.Sample { tag: 1, value: 10 },
                     data.Sample { tag: 17, value: 32 }
                 ]
                 var packets: [data.Packet; 3] = [data.Packet { tag: 0, value: -1 }; 3]
                 io.println(encode.write(&mut packets[1..], &samples))
                 io.println(decode.read(&packets, &mut samples[1..]))
                 io.println(packets[0].value)
                 io.println(samples[0].value)
                 io.println(samples[1].value)
                 return 0
             }",
        ),
    ]);
    let program = compile_file(dir.0.join("app/main.rakit")).unwrap();
    let layout = program.layout();
    assert_eq!(layout.matches("model.Sample (size 8, align 4)").count(), 1);
    assert_eq!(layout.matches("model.Packet (size 5, align 1)").count(), 1);
    run(&dir, "2\n17\n-1\n10\n42\n");
}

#[test]
fn public_signatures_cannot_expose_private_sequence_elements() {
    for ty in ["&[Item]", "&mut [Item]", "&[Item; 2]", "&mut [Item; 2]"] {
        let library = format!(
            "import other
             packed struct Item {{ n: i32 }}
             pub fn count(items: {ty}) -> i32 {{ return items.len }}"
        );
        check_error(
            &[
                ("main.rakit", "import library fn main() -> i32 { return 0 }"),
                ("other.rakit", "pub struct Item { n: i32 }"),
                ("library.rakit", &library),
            ],
            "a public signature cannot expose a private struct",
        );
    }
}

#[test]
fn identical_struct_names_and_layouts_in_different_modules_remain_distinct() {
    let definition = "pub struct Item { value: i32 }";
    let left = format!(
        "{definition}
         pub fn fixed(xs: &[Item; 2]) -> i32 {{ return xs.len }}
         pub fn slice(xs: &mut [Item]) -> i32 {{ return xs.len }}"
    );
    for (call, expected) in [
        (
            "left.fixed(&xs)",
            "expected &[left.Item; 2], found &[right.Item; 2]",
        ),
        (
            "left.slice(&mut xs[..])",
            "expected &mut [left.Item], found &mut [right.Item]",
        ),
    ] {
        let main = format!(
            "import left
             import right as data
             fn main() -> i32 {{
                 var xs = [data.Item {{ value: 1 }}; 2]
                 return {call}
             }}"
        );
        check_error(
            &[
                ("main.rakit", &main),
                ("left.rakit", &left),
                ("right.rakit", definition),
            ],
            expected,
        );
    }
}

#[test]
fn telemetry_example_works_away_from_the_source_tree() {
    let dir = project(&[
        (
            "main.rakit",
            include_str!("../examples/telemetry/main.rakit"),
        ),
        (
            "sensors/scale.rakit",
            include_str!("../examples/telemetry/sensors/scale.rakit"),
        ),
    ]);
    compile_file(dir.0.join("app/main.rakit")).unwrap();
    run(&dir, "Channel\n3\nMillivolts\n1652\n");
}

#[test]
fn builtin_modules_handle_signed_extremes_rotation_counts_and_non_letters() {
    let source = "
        import std.math as m
        import std.bits
        import std.ascii as bytes
        import std.io as out
        const MAX: u64 = 0xFFFFFFFFFFFFFFFF
        fn main() -> i32 {
            out.println(m.magnitude(-2147483648))
            out.println(m.clamp(17, 10, -5))
            out.println(m.gcd(0, 0))
            out.println(m.gcd(MAX, 255))
            out.println(bits.count_ones(MAX))
            out.println(bits.is_power_of_two(0))
            out.println(bits.is_power_of_two(1 << 63))
            out.println(bits.rotate_left(1, bits.WIDTH + 1))
            out.println(bits.rotate_right(1, 1))
            out.println(bits.rotate_right(MAX, bits.WIDTH))
            out.println(bytes.to_lower(0x41))
            out.println(bytes.to_upper(0x7a))
            out.println(bytes.to_upper(0xff))
            out.println(bytes.is_alpha(bytes.SPACE))
            io.println(bytes.is_digit(0x39))
            return 0
        }
    ";
    compile(source).unwrap();
    native::expect_program(source, 0,
        "2147483648\n10\n0\n255\n64\nfalse\ntrue\n2\n9223372036854775808\n18446744073709551615\n97\n90\n255\nfalse\ntrue\n");
}

#[test]
fn qualified_names_require_visible_exports() {
    let hidden = "struct Secret { n: i32 } const N: i32 = 9 fn read() -> i32 { return N }";
    for (expr, reason) in [
        ("data.read()", "no public function 'read'"),
        ("data.N", "no public constant 'N'"),
        ("size_of(data.Secret)", "unknown struct type 'data.Secret'"),
        (
            "data.Secret { n: 2 }.n",
            "unknown struct type 'data.Secret'",
        ),
    ] {
        let main = format!("import hidden as data fn main() -> i32 {{ return {expr} }}");
        check_error(&[("main.rakit", &main), ("hidden.rakit", hidden)], reason);
    }
    check_error(
        &[
            ("main.rakit", "import hidden fn main() -> i32 { return 0 }"),
            (
                "hidden.rakit",
                "struct Item { n: i32 } pub fn get(x: &Item) -> i32 { return x.n }",
            ),
        ],
        "a public signature cannot expose a private struct",
    );
}

#[test]
fn imported_modules_cannot_capture_entry_names_or_supply_the_entry_point() {
    check_error(
        &[
            (
                "main.rakit",
                "import child const N: i32 = 4 fn main() -> i32 { return child.read() }",
            ),
            ("child.rakit", "pub fn read() -> i32 { return N }"),
        ],
        "child.N",
    );
    check_error(
        &[
            ("main.rakit", "import child"),
            ("child.rakit", "pub fn main() -> i32 { return 0 }"),
        ],
        "missing entry point",
    );
}

#[test]
fn import_headers_and_aliases_are_checked_before_lowering() {
    for (source, reason) in [
        (
            "import std.bits import std.bits as other",
            "duplicate import",
        ),
        (
            "import std.bits import std.math as bits",
            "duplicate module alias",
        ),
        ("import std.bits as add", "conflicts with a built-in"),
        ("import std.bits as io", "conflicts with a built-in"),
        ("import std.missing", "unknown standard module"),
        ("import ..outside", "expected a module name"),
        (
            "fn main() -> i32 { return 0 } import std.io",
            "imports must precede",
        ),
        (
            "import std.bits const bits: u8 = 1",
            "conflicts with a module alias",
        ),
        (
            "import std.io as log fn main() -> i32 { let log = 1 return log }",
            "conflicts with a module alias",
        ),
        (
            "import std.math fn f(math: i32) -> i32 { return math }",
            "conflicts with a module alias",
        ),
        (
            "import std.bits fn main() -> i32 { return bits.INDEX_MASK as i32 }",
            "no public constant",
        ),
        ("import local", "use compile_file"),
    ] {
        let error = compile(source).unwrap_err();
        assert!(error.message.contains(reason), "{source}: {error}");
        assert!(error.span.end <= source.len());
    }
}

#[test]
fn missing_modules_and_cycles_point_at_the_import() {
    let main = ("main.rakit", "import a fn main() -> i32 { return 0 }");
    check_error(&[main], "main.rakit:1:1: error: cannot import 'a'");
    check_error(
        &[main, ("a.rakit", "import main")],
        "cannot import the entry file",
    );
    check_error(
        &[main, ("a.rakit", "import b"), ("b.rakit", "\nimport a")],
        "b.rakit:2:1: error: import cycle: a -> b -> a",
    );
}

#[test]
fn imported_errors_use_original_byte_offsets_including_eof() {
    for (source, expected) in [
        (
            "// UTF-8 π\npub fn f() -> i32 {\n    return true\n}",
            "lib.rakit:3:12: error: expected i32, found bool",
        ),
        (
            "import std.bits\nconst N: u8 = 256",
            "lib.rakit:2:15: error:",
        ),
        ("fn bad() -> i32 {\n", "lib.rakit:2:1: error:"),
        ("// tests\nπ", "lib.rakit:2:1: error:"),
    ] {
        check_error(
            &[
                ("main.rakit", "import lib fn main() -> i32 { return 0 }"),
                ("lib.rakit", source),
            ],
            expected,
        );
    }
}

#[cfg(unix)]
#[test]
fn imports_cannot_follow_symlinks_outside_the_entry_directory() {
    let dir = project(&[("main.rakit", "import data fn main() -> i32 { return 0 }")]);
    fs::write(dir.0.join("private.rakit"), "").unwrap();
    std::os::unix::fs::symlink("../private.rakit", dir.0.join("app/data.rakit")).unwrap();
    let error = compile_file(dir.0.join("app/main.rakit")).unwrap_err();
    assert!(error.contains("outside the entry directory"), "{error}");
}

#[test]
fn layout_queries_and_ordinary_functions_accept_their_own_arguments() {
    let program = "
        import std.bits
        import std.math as m
        struct Sample { byte: u8 }
        fn main() -> i32 {
            io.println(size_of(Sample))
            io.println(size_of(bits.WIDTH))
            io.println(align_of(m.min(3, 4)))
            io.println(offset_of(m.max(3, 4), 2))
            return 0
        }
        fn size_of(x: u64) -> u64 { return x }
        fn align_of(x: i32) -> i32 { return x }
        fn offset_of(x: i32, y: i32) -> i32 { return x - y }
    ";
    compile(program).unwrap();
    native::expect_program(program, 0, "1\n64\n3\n2\n");
}

#[test]
fn import_depth_includes_cached_dependencies_in_either_order() {
    let dir = project(&[("d64.rakit", "")]);
    for i in 1..64 {
        fs::write(
            dir.0.join(format!("app/d{i}.rakit")),
            format!("import d{}", i + 1),
        )
        .unwrap();
    }
    let path = dir.0.join("app/main.rakit");
    for imports in ["import d2", "import d1 import d2", "import d2 import d1"] {
        fs::write(&path, format!("{imports} fn main() -> i32 {{ return 0 }}")).unwrap();
        let result = compile_file(&path);
        if imports == "import d2" {
            result.unwrap();
        } else {
            assert!(result
                .unwrap_err()
                .contains("import nesting exceeds 64 modules"));
        }
    }
}

#[test]
fn byte_helpers_use_slice_relative_offsets_and_modify_only_the_selected_region() {
    let source = "
        import std.bytes as b
        import std.ascii
        fn main() -> i32 {
            var buf: [u8; 6] = [42, 0, 255, 0, 255, 7]
            io.println(b.find(&buf[1..], 255))
            io.println(b.find(&buf[1..], 42))
            io.println(b.find(&buf[2..2], 0))
            io.println(b.count(&buf[..4], 255))
            io.println(b.count(&buf[..0], 0))
            io.println(b.equal(&buf[1..3], &buf[3..5]))
            io.println(b.equal(&buf[1..3], &buf[1..2]))
            io.println(b.equal(&buf[1..3], &buf[2..4]))
            io.println(b.equal(&buf[..0], &buf[6..]))
            io.println(b.fill(&mut buf[1..5], 0))
            io.println(b.fill(&mut buf[6..], 42))
            io.println(b.count(&buf[..], 0))
            io.println(buf[0])
            io.println(buf[5])
            var i = 0
            while i < 256 {
                if ascii.is_space(i as u8) { io.println(i) }
                i = i + 1
            }
            return 0
        }
    ";
    compile(source).unwrap();
    native::expect_program(
        source,
        0,
        "1\n-1\n-1\n1\n0\ntrue\nfalse\nfalse\ntrue\n4\n0\n4\n42\n7\n9\n10\n11\n12\n13\n32\n",
    );
}

#[test]
fn local_read_and_write_functions_keep_their_own_signatures() {
    let dir = project(&[
        (
            "main.rakit",
            "
            import appdata as stream
            import std.io as console
            const END: i32 = stream.LIMIT
            fn main() -> i32 {
                let a = [stream.read(); 4]
                console.println(stream.write(&a[1..END]))
                return 0
            }
        ",
        ),
        (
            "appdata.rakit",
            "
            pub const LIMIT: i32 = 3
            pub fn read() -> i16 { return 7 }
            pub fn write(xs: &[i16]) -> i32 { return (xs[0] as i32) + xs.len }
        ",
        ),
    ]);
    compile_file(dir.0.join("app/main.rakit")).unwrap();
    run(&dir, "9\n");
}

#[test]
fn process_intrinsics_respect_aliases_and_module_boundaries() {
    let dir = project(&[
        (
            "main.rakit",
            r#"
            import tools as helper
            import local as env
            fn main() -> i32 {
                if env.arg_count() != 42 { return 1 }
                return helper.run("missing\0suffix")
            }
        "#,
        ),
        ("local.rakit", "pub fn arg_count() -> i32 { return 42 }"),
        (
            "tools.rakit",
            r#"
            import std.fs as files
            import std.env as args
            pub fn run(path: &[u8]) -> i32 {
                io.println(files.open(path))
                io.println(args.arg_count())
                return 0
            }
        "#,
        ),
    ]);
    let program = compile_file(dir.0.join("app/main.rakit")).unwrap();
    assert!(program.ir().contains("call local.arg_count("));
    assert!(program.ir().contains("= fs.open "));
    run(&dir, "-22\n1\n");
    for call in ["env.arg_count()", "fs.close(0)"] {
        assert!(compile(&format!("fn main() -> i32 {{ return {call} }}")).is_err());
    }
    let error = compile("import std.fs fn main() -> i32 { return fs.missing(1) }").unwrap_err();
    assert!(error.message.contains("no public function 'missing'"));
}

#[test]
fn deferred_calls_resolve_imports_in_the_defining_module() {
    let dir = project(&[
        (
            "main.rakit",
            r#"
            import worker
            fn main() -> i32 {
                defer io.println("main")
                return worker.run()
            }
        "#,
        ),
        (
            "worker.rakit",
            r#"
            import log as out
            import std.fs as files
            const FD: i32 = 1
            fn name() -> i32 { return 7 }
            pub fn run() -> i32 {
                defer out.number(name())
                defer files.write_all(FD, "worker\n")
                return 0
            }
        "#,
        ),
        (
            "log.rakit",
            "pub fn number(x: i32) -> i32 { io.println(x) return x }",
        ),
    ]);
    compile_file(dir.0.join("app/main.rakit")).unwrap();
    run(&dir, "worker\n7\nmain\n");
}
