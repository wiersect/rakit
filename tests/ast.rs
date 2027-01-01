mod common;

use common::TempDir;
use rakitc::ast_file;
use std::fs;
use std::process::{Command, Output};

fn render(source: &str) -> String {
    let dir = TempDir::new();
    let path = dir.0.join("lib.rakit");
    fs::write(&path, source).unwrap();
    ast_file(path).unwrap()
}

// The CLI must not need an assembler, linker or main function for this mode.
fn cli(dir: &TempDir, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_rakitc"))
        .current_dir(&dir.0)
        .env("PATH", &dir.0)
        .args(["--emit", "ast", "lib.rakit"])
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn source_order_aliases_and_original_spellings_survive_resolution() {
    let dir = TempDir::new();
    fs::write(
        dir.0.join("wire.rakit"),
        "pub struct Frame { code: u8 }
         pub const TAG: u8 = 1
         pub fn get(f: &Frame) -> u8 { return f.code }",
    )
    .unwrap();
    let path = dir.0.join("lib.rakit");
    fs::write(
        &path,
        r#"import wire as w
           import std.io as out
           // A comment with non-ASCII text π and a fake opening brace {
           pub const BASE: i32 = (offset_of(w.Frame, code,))
           pub packed struct Pair { a: u8, b: bool, }
           fn inspect( xs : & mut [w . Frame ; 002], // ignore this comma ,
                       text: &[u8], ) -> u8 {
               let item = ((w.Frame { code: (w.TAG) }))
               defer out.println("π\n\"")
               out.write(("raw\t\\"))
               return (w.get(&item)) + 0X0F
           }
           const MASK : u8 = 001"#,
    )
    .unwrap();
    let expected = r#"pub const BASE: i32
  call offset_of
    field Frame
      name w
    name code
pub packed struct Pair
  field a: u8
  field b: bool
fn inspect(xs: &mut [w.Frame; 002], text: &[u8],) -> u8
  let item
    struct w.Frame
      init code
        field TAG
          name w
  defer
    call out.println
      text "π\n\""
  call out.write
    text "raw\t\\"
  return
    binary +
      call w.get
        unary &
          name item
      integer 0X0F
const MASK: u8
  integer 001
"#;
    assert_eq!(ast_file(path).unwrap(), expected);
    let out = cli(&dir, &[]);
    assert!(out.status.success(), "{out:?}");
    assert!(out.stderr.is_empty());
    assert_eq!(out.stdout, expected.as_bytes());
}

#[test]
fn statement_tree_preserves_control_flow_and_compound_assignments() {
    let source = "fn work(n: i32) -> bool {
        var i: i32 = 0
        while i < n {
            if ready || done && !ok { break }
            else if skip { i += 1 continue } else {}
            { data[i].flag <<= 2 }
        }
        *p = add.wrap((a + b) * c, -n as i32)
        return n
    }";
    let expected = "fn work(n: i32) -> bool
  var i: i32
    integer 0
  while
    binary <
      name i
      name n
    if
      binary ||
        name ready
        binary &&
          name done
          unary !
            name ok
      then
        break
      else
        if
          name skip
          then
            assign +=
              name i
              integer 1
            continue
    block
      assign <<=
        field flag
          index
            name data
            name i
        integer 2
  assign =
    unary *
      name p
    call add.wrap
      binary *
        binary +
          name a
          name b
        name c
      cast i32
        unary -
          name n
  return
    name n
";
    assert_eq!(render(source), expected);
}

#[test]
fn arrays_and_slices_distinguish_missing_bounds_and_nested_values() {
    let source = "fn f() -> i32 {
        var a = [(1); 002]
        let b = [a[0], a.len]
        visit(&mut a[..], &b[..1], &a[i..], &b[lo..hi])
        return 0
    }";
    let expected = "fn f() -> i32
  var a
    repeat
      integer 1
      integer 002
  let b
    array
      index
        name a
        integer 0
      field len
        name a
  call visit
    unary &mut
      slice ..
        name a
    unary &
      slice ..hi
        name b
        integer 1
    unary &
      slice lo..
        name a
        name i
    unary &
      slice lo..hi
        name b
        name lo
        name hi
  return
    integer 0
";
    assert_eq!(render(source), expected);
}

#[test]
fn empty_and_import_only_sources_have_no_tree_nodes() {
    assert_eq!(render(""), "");
    assert_eq!(render("import std.ascii // no declarations"), "");
}

#[test]
fn ast_output_is_only_replaced_after_successful_parsing_and_import_resolution() {
    let dir = TempDir::new();
    let path = dir.0.join("lib.rakit");
    let out = dir.0.join("tree.txt");
    let args = ["-o", "tree.txt"];
    fs::write(&path, "fn f() -> i32 { return true }").unwrap();
    let ok = cli(&dir, &args);
    assert!(ok.status.success(), "{ok:?}");
    assert!(ok.stdout.is_empty() && ok.stderr.is_empty());
    let expected = "fn f() -> i32\n  return\n    bool true\n";
    assert_eq!(fs::read_to_string(&out).unwrap(), expected);
    fs::write(dir.0.join("broken.rakit"), "fn f() -> i32 { return }").unwrap();
    for (source, culprit) in [
        ("import missing", "cannot import 'missing'"),
        ("import broken", "broken.rakit:1:"),
        ("fn f() -> i32 { x += }", "lib.rakit:1:"),
    ] {
        fs::write(&path, source).unwrap();
        let error = ast_file(&path).unwrap_err();
        assert!(error.contains(culprit), "{error}");
        let failed = cli(&dir, &args);
        assert!(!failed.status.success());
        assert!(failed.stdout.is_empty());
        assert!(String::from_utf8(failed.stderr).unwrap().contains(culprit));
        assert_eq!(fs::read_to_string(&out).unwrap(), expected);
    }
}
