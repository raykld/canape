//! La signature des mises à jour. Une version de Canapé finit par 88 octets : `CANAPEv1`, le numéro de version
//! (16 octets, complété par des zéros) et une signature Ed25519 de tout le reste. La clé privée ne quitte pas le PC
//! de celui qui fabrique l'appli : un hôte peut transmettre une version, jamais en fabriquer une fausse.
use iroh::{PublicKey, SecretKey, Signature};

const MARQUE: &[u8; 8] = b"CANAPEv1";
const FIN: usize = 8 + 16 + 64;
const CLE: &str = include_str!("../cle-publique.txt");

fn message(corps: &[u8], version: &[u8]) -> Vec<u8> {
    [b"canape-maj\0", version, corps].concat()
}

/// Numéro de version, s'il ressemble à 1.2.3.
pub fn numero(v: &str) -> Option<[u32; 3]> {
    let mut n = v.split('.').map(|x| x.parse::<u32>().ok());
    let r = [n.next()??, n.next()??, n.next()??];
    n.next().is_none().then_some(r)
}

/// La version de ce programme, seulement si la signature est bonne.
pub fn version_signee(exe: &[u8]) -> Option<String> {
    lit(exe, &CLE.trim().parse().ok()?)
}

fn lit(exe: &[u8], cle: &PublicKey) -> Option<String> {
    let (corps, fin) = exe.split_at_checked(exe.len().checked_sub(FIN)?)?;
    let (version, signature) = fin.strip_prefix(MARQUE)?.split_at(16);
    cle.verify(&message(corps, version), &Signature::from_bytes(signature.try_into().ok()?)).ok()?;
    let v = std::str::from_utf8(version).ok()?.trim_end_matches('\0');
    numero(v).map(|_| v.to_string())
}

/// Pour l'outil `signe` : rend le programme avec sa signature, à la place de l'ancienne s'il y en avait une.
pub fn signe(exe: &[u8], version: &str, cle: &SecretKey) -> Option<Vec<u8>> {
    numero(version).filter(|_| version.len() <= 16)?;
    let corps = match exe.len().checked_sub(FIN) {
        Some(n) if exe[n..].starts_with(MARQUE) => &exe[..n],
        _ => exe,
    };
    let mut v = [0; 16];
    v[..version.len()].copy_from_slice(version.as_bytes());
    let s = cle.sign(&message(corps, &v));
    Some([corps, MARQUE, &v, &s.to_bytes()].concat())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signature() {
        let (bonne, autre) = (SecretKey::from_bytes(&[7; 32]), SecretKey::from_bytes(&[8; 32]));
        let s = signe(b"le programme", "1.2.3", &bonne).unwrap();
        assert_eq!(lit(&s, &bonne.public()).as_deref(), Some("1.2.3"));
        assert_eq!(lit(&s, &autre.public()), None, "signé par quelqu'un d'autre");
        for i in 0..s.len() {
            let mut x = s.clone();
            x[i] ^= 1;
            assert_eq!(lit(&x, &bonne.public()), None, "octet {i} changé");
        }
        assert!(lit(b"", &bonne.public()).is_none() && lit(&s[1..], &bonne.public()).is_none());
        let deux = signe(&s, "1.10.0", &bonne).unwrap();
        assert_eq!((deux.len(), lit(&deux, &bonne.public()).as_deref()), (s.len(), Some("1.10.0")));
        assert!(numero("1.10.0") > numero("1.9.9") && numero("1.2").is_none() && numero("1.2.3.4").is_none());
    }
}
