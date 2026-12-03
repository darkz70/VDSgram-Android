//! Command line entry point of the TL code generator.
//!
//! ```text
//! vdsgram-tlgen <schema.tl> <output-dir>
//! ```

use std::env;
use std::fs;
use std::path::Path;
use std::process::ExitCode;

use vdsgram_crypto::sha256;
use vdsgram_tlgen::emit;
use vdsgram_tlgen::schema::Schema;

const USAGE: &str = "usage: vdsgram-tlgen <schema.tl> <output-dir>";

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{:02x}", byte)).collect()
}

fn run(schema_path: &Path, out_dir: &Path) -> Result<String, String> {
    let text = fs::read_to_string(schema_path).map_err(|e| format!("{}: {}", schema_path.display(), e))?;
    let schema = Schema::parse(&text).map_err(|e| format!("{}: {}", schema_path.display(), e))?;
    schema.validate().map_err(|e| format!("{}: {}", schema_path.display(), e))?;
    let source = schema_path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "schema.tl".to_string());
    let generated = emit::generate(&schema, &source, &hex(&sha256(text.as_bytes())))?;
    fs::create_dir_all(out_dir).map_err(|e| format!("{}: {}", out_dir.display(), e))?;
    for (name, contents) in [
        ("objects.rs", &generated.objects),
        ("types.rs", &generated.types),
        ("functions.rs", &generated.functions),
    ] {
        let path = out_dir.join(name);
        fs::write(&path, contents).map_err(|e| format!("{}: {}", path.display(), e))?;
    }
    Ok(format!(
        "{} constructors, {} functions, {} types",
        schema.constructors().count(),
        schema.functions().count(),
        schema.types().len()
    ))
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().collect();
    if args.len() != 3 {
        eprintln!("{}", USAGE);
        return ExitCode::from(2);
    }
    match run(Path::new(&args[1]), Path::new(&args[2])) {
        Ok(summary) => {
            println!("vdsgram-tlgen: {} -> {}", args[1], args[2]);
            println!("{}", summary);
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("vdsgram-tlgen: {}", error);
            ExitCode::FAILURE
        }
    }
}
