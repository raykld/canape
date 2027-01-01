//! Signe une version de Canapé : `signe <clé privée> <canape.exe> <version> <sortie>`.
//! Si la clé n'existe pas, elle est créée et sa partie publique est affichée (à mettre dans `cle-publique.txt`).
use iroh::SecretKey;

fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let cle = match std::fs::read(&a[0]) {
        Ok(b) => SecretKey::from_bytes(b.as_slice().try_into()?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let c = SecretKey::generate();
            std::fs::write(&a[0], c.to_bytes())?;
            c
        }
        Err(e) => return Err(e.into()),
    };
    println!("{}", cle.public());
    if let [_, exe, version, sortie] = &a[..] {
        let s = canape_net::signe(&std::fs::read(exe)?, version, &cle).ok_or_else(|| anyhow::anyhow!("version illisible"))?;
        anyhow::ensure!(canape_net::version_signee(&s).as_deref() == Some(version), "la clé publique de l'appli n'est pas la bonne");
        std::fs::write(sortie, s)?;
    }
    Ok(())
}
