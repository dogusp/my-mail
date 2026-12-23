//! Writes the first inputs of `pst_open`: a small file in every layout and encoding.

mod common;
#[path = "../tests/maker/mod.rs"]
mod maker;

fn main() -> std::io::Result<()> {
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("corpus/pst_open");
    std::fs::create_dir_all(&folder)?;
    for (index, layout) in maker::LAYOUTS.into_iter().enumerate() {
        for (coding, name) in maker::CODINGS
            .into_iter()
            .zip(["none", "permute", "cyclic", "hidden"])
        {
            let mut file = common::small(layout);
            file.coding = coding;
            std::fs::write(
                folder.join(format!("{index}-{name}.pst")),
                file.make().bytes,
            )?;
        }
    }
    Ok(())
}
