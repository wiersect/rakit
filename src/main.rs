//! Command-line driver for the Rakit bootstrap compiler.
use std::env;
use std::ffi::OsStr;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{self, Command, ExitCode};

const HELP: &str = "\
Usage: rakitc [OPTIONS] <FILE.rakit>

By default, build a Linux x86-64 executable beside the source file.

  --check             Check the program without writing output
  --emit MODE         Output tokens, deps, symbols, outline, ast, layout, ir, asm, or exe (default)
  -o PATH             Set the output path (text defaults to standard output)
  -h, --help          Print this help
  -V, --version       Print the compiler version";

#[derive(PartialEq, Eq, Clone, Copy)]
enum Mode {
    Check,
    Tokens,
    Deps,
    Symbols,
    Outline,
    Ast,
    Layout,
    Ir,
    Asm,
    Exe,
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let mut mode = None;
    let mut output = None;
    let mut input = None;
    let mut args = env::args_os().skip(1);
    let mut positional = false;
    while let Some(arg) = args.next() {
        let option = if positional { None } else { arg.to_str() };
        match option {
            Some("--help" | "-h") => {
                println!("{HELP}");
                return Ok(());
            }
            Some("--version" | "-V") => {
                println!("rakitc {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            Some("--") => positional = true,
            Some("--check" | "--emit") => {
                if mode.is_some() {
                    return Err("error: choose one output mode".into());
                }
                mode = Some(if arg == "--check" {
                    Mode::Check
                } else {
                    match args.next().as_deref().and_then(OsStr::to_str) {
                        Some("tokens") => Mode::Tokens,
                        Some("deps") => Mode::Deps,
                        Some("symbols") => Mode::Symbols,
                        Some("outline") => Mode::Outline,
                        Some("ast") => Mode::Ast,
                        Some("layout") => Mode::Layout,
                        Some("ir") => Mode::Ir,
                        Some("asm") => Mode::Asm,
                        Some("exe") => Mode::Exe,
                        _ => return Err(
                            "error: --emit expects tokens, deps, symbols, outline, ast, layout, ir, asm, or exe"
                                .into(),
                        ),
                    }
                });
            }
            Some("-o") => {
                if output.is_some() {
                    return Err("error: specify -o only once".into());
                }
                output = Some(PathBuf::from(
                    args.next().ok_or("error: -o requires a path")?,
                ));
            }
            Some(s) if s.starts_with('-') => {
                return Err(format!("error: unknown option '{s}'\n{HELP}"))
            }
            _ => {
                if input.is_some() {
                    return Err("error: expected a single entry file".into());
                }
                input = Some(PathBuf::from(arg));
            }
        }
    }
    let mode = mode.unwrap_or(Mode::Exe);
    let input = input.ok_or_else(|| format!("error: missing input file\n{HELP}"))?;
    if input.extension() != Some(OsStr::new("rakit")) {
        return Err("error: expected a source file with the .rakit extension".into());
    }
    if mode == Mode::Check && output.is_some() {
        return Err("error: --check does not accept an output path".into());
    }
    let contents = match mode {
        Mode::Tokens => {
            let source = fs::read_to_string(&input)
                .map_err(|e| format!("error: cannot read '{}': {e}", input.display()))?;
            rakitc::token_listing(&source)
                .map_err(|error| error.render(&input.to_string_lossy(), &source))?
        }
        Mode::Check => {
            rakitc::compile_file(&input)?;
            return Ok(());
        }
        Mode::Deps => rakitc::dependencies_file(&input)?,
        Mode::Symbols => rakitc::symbols_file(&input)?,
        Mode::Outline => rakitc::outline_file(&input)?,
        Mode::Ast => rakitc::ast_file(&input)?,
        Mode::Ir => rakitc::compile_file(&input)?.ir(),
        Mode::Layout => rakitc::compile_file(&input)?.layout(),
        Mode::Asm | Mode::Exe => rakitc::compile_file(&input)?.assembly(),
    };
    let implicit = mode == Mode::Exe && output.is_none();
    if implicit {
        output = Some(input.with_extension(""));
    }
    if let Some(path) = output {
        write_output(&input, &path, &contents, mode, implicit)
            .map_err(|e| format!("error: cannot build '{}': {e}", path.display()))
    } else {
        io::stdout()
            .lock()
            .write_all(contents.as_bytes())
            .map_err(|e| format!("error: cannot write output: {e}"))
    }
}

/// Build beside the destination, so the final rename never crosses file systems.
struct Staging(PathBuf);

impl Staging {
    fn create(parent: &Path) -> io::Result<Self> {
        for i in 0..128 {
            let path = parent.join(format!(".rakitc-{}-{i}", process::id()));
            let mut builder = fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            match builder.create(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
        Err(io::Error::other("cannot create a build directory"))
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn write_output(
    input: &Path,
    output: &Path,
    contents: &str,
    mode: Mode,
    implicit: bool,
) -> io::Result<()> {
    if let Ok(metadata) = output.symlink_metadata() {
        if !metadata.is_file() {
            return Err(io::Error::other("output must be a regular file"));
        }
        if output.extension() == Some(OsStr::new("rakit"))
            || input.canonicalize()? == output.canonicalize()?
        {
            return Err(io::Error::other(
                "refusing to overwrite a source file, choose another path with -o",
            ));
        }
        if implicit {
            // A name like notes.txt.rakit must not silently replace notes.txt.
            let mut magic = [0; 4];
            if fs::File::open(output)?.read_exact(&mut magic).is_err() || magic != *b"\x7fELF" {
                return Err(io::Error::other(
                    "the default output exists and is not an ELF file, choose another path with -o",
                ));
            }
        }
    }
    // Use an absolute staging directory so tools cannot interpret paths as options.
    let parent = output.parent().unwrap_or(Path::new("."));
    let dir = Staging::create(&env::current_dir()?.join(parent))?;
    let result = dir.0.join("result");
    if mode == Mode::Exe {
        fs::write(dir.0.join("program.asm"), contents)?;
        tool(
            &dir.0,
            "nasm",
            &["-f", "elf64", "-o", "program.o", "program.asm"],
        )?;
        tool(
            &dir.0,
            "ld",
            &["-m", "elf_x86_64", "-o", "result", "program.o"],
        )?;
    } else {
        fs::write(&result, contents)?;
    }
    fs::rename(result, output)
}

fn tool(dir: &Path, tool: &str, args: &[&str]) -> io::Result<()> {
    let output = Command::new(tool)
        .args(args)
        .current_dir(dir)
        .output()
        .map_err(|e| io::Error::other(format!("cannot run '{tool}' (check PATH): {e}")))?;
    if !output.status.success() {
        return Err(io::Error::other(format!(
            "'{tool}' failed with {}\n{}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim_end()
        )));
    }
    Ok(())
}
