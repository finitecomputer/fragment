// Two code.storage fakes and two Workers AI fakes, for the two sides: their
// URLs and the org's key on stdout, up until stdin ends.
use fragment_fakes::codestorage::{generate_org_key_pem, CodeStorage, Options};
use std::io::Read;
fn main() -> anyhow::Result<()> {
    let key = generate_org_key_pem();
    let start = || CodeStorage::start(Options { org: "dev".into(), org_key_pem: Some(key.clone()), ..Options::default() });
    let (a, b) = (start()?, start()?);
    println!("{}\n{}\n{}", a.url, b.url, key.replace('\n', "\\n"));
    std::io::stdin().read_to_end(&mut Vec::new())?;
    Ok(())
}
