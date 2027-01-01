//! L'invitation : `CANAPE-` puis des lettres et des chiffres, à coller n'importe où.
//!
//! Dedans : version et nombre d'adresses (1), identité de l'hôte (32), code secret (5), relais (1), port (2),
//! adresses IPv4 (4 chacune), somme de contrôle (4). Le tout en base32 : pas de `_` ni de `-` que Discord
//! mangerait, et majuscules ou minuscules, c'est pareil.

use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};

use anyhow::{Result, bail};
use data_encoding::BASE32_NOPAD;
use iroh::{EndpointAddr, PublicKey, RelayMode, RelayUrl};

const PREFIXE: &str = "CANAPE-";
const FORMAT: u8 = 1;
/// Sans I, L, O, 0 ni 1 : on peut le lire à voix haute.
const ALPHABET: &[u8; 31] = b"23456789ABCDEFGHJKMNPQRSTUVWXYZ";
const FIXE: usize = 1 + 32 + 5 + 1 + 2 + 4;
pub const ADRESSES_MAX: usize = 15;

#[derive(Clone, Debug, PartialEq)]
pub struct Invitation {
    pub id: PublicKey,
    pub code: String,
    pub relais: Option<RelayUrl>,
    /// Adresses IPv4 directes, toutes sur le même port.
    pub port: u16,
    pub ips: Vec<Ipv4Addr>,
}

pub fn nouveau_code() -> String {
    use rand::RngExt;
    let mut r = rand::rng();
    (0..8).map(|_| ALPHABET[r.random_range(0..ALPHABET.len())] as char).collect()
}

/// Les relais publics, toujours dans le même ordre : l'invitation n'en garde que le numéro.
fn relais_connus() -> Vec<RelayUrl> {
    let mut v: Vec<RelayUrl> = RelayMode::Default.relay_map().urls();
    v.sort();
    v
}

fn crc32(b: &[u8]) -> u32 {
    !b.iter().fold(!0u32, |c, &o| {
        (0..8).fold(c ^ o as u32, |c, _| (c >> 1) ^ (0xEDB8_8320 & (c & 1).wrapping_neg()))
    })
}

impl Invitation {
    pub fn texte(&self) -> String {
        let ips = &self.ips[..self.ips.len().min(ADRESSES_MAX)];
        let mut b = vec![FORMAT << 4 | ips.len() as u8];
        b.extend_from_slice(self.id.as_bytes());
        let n = self.code.bytes().fold(0u64, |n, c| {
            n * 31 + ALPHABET.iter().position(|&a| a == c).unwrap_or(0) as u64
        });
        b.extend_from_slice(&n.to_le_bytes()[..5]);
        let relais = self.relais.as_ref().and_then(|r| relais_connus().iter().position(|c| c == r));
        b.push(relais.map_or(0, |i| i as u8 + 1));
        b.extend_from_slice(&self.port.to_le_bytes());
        ips.iter().for_each(|ip| b.extend_from_slice(&ip.octets()));
        b.extend_from_slice(&crc32(&b).to_le_bytes());
        format!("{PREFIXE}{}", BASE32_NOPAD.encode(&b))
    }

    /// Cherche dans un texte quelconque : autour, dedans, il peut y avoir des espaces, des retours à la
    /// ligne, des guillemets ou de la mise en forme.
    pub fn lit(texte: &str) -> Result<Invitation> {
        // un message collé, pas un roman : on ne fouille pas plus loin
        let net: Vec<u8> = texte.chars().take(20_000).filter(|c| c.is_alphanumeric() || *c == '-')
            .map(|c| if c.is_ascii() { c.to_ascii_uppercase() as u8 } else { b'?' }).collect();
        let mut vue = false;
        for i in 0..net.len().saturating_sub(PREFIXE.len() - 1) {
            if !net[i..].starts_with(PREFIXE.as_bytes()) {
                continue;
            }
            vue = true;
            let suite: Vec<u8> = net[i + PREFIXE.len()..].iter().copied().filter(|&c| c != b'-')
                .take(taille_texte(ADRESSES_MAX)).collect();
            if let Some(ok) = Self::decode(&suite) {
                return Ok(ok);
            }
        }
        if vue {
            bail!("Cette invitation est coupée ou abîmée : recopie-la en entier.")
        }
        bail!("Ce n'est pas une invitation Canapé.")
    }

    fn decode(suite: &[u8]) -> Option<Invitation> {
        // les 8 premiers caractères font 5 octets, dont celui qui dit combien il y a d'adresses
        let tete = BASE32_NOPAD.decode(suite.get(..8)?).ok()?[0];
        let n = (tete & 15) as usize;
        if tete >> 4 != FORMAT {
            return None;
        }
        let b = BASE32_NOPAD.decode(suite.get(..taille_texte(n))?).ok()?;
        let (corps, somme) = b.split_at(b.len() - 4);
        if crc32(corps).to_le_bytes() != somme {
            return None;
        }
        let mut chiffres = corps[33..38].iter().rev().fold(0u64, |n, &o| n << 8 | o as u64);
        let mut code = [0u8; 8];
        for c in code.iter_mut().rev() {
            *c = ALPHABET[(chiffres % 31) as usize];
            chiffres /= 31;
        }
        Some(Invitation {
            id: PublicKey::from_bytes(corps[1..33].try_into().ok()?).ok()?,
            code: String::from_utf8(code.to_vec()).ok()?,
            relais: (corps[38] as usize).checked_sub(1).and_then(|i| relais_connus().into_iter().nth(i)),
            port: u16::from_le_bytes([corps[39], corps[40]]),
            ips: corps[41..].chunks_exact(4).map(|a| Ipv4Addr::new(a[0], a[1], a[2], a[3])).collect(),
        })
    }

    pub fn adresse(&self) -> EndpointAddr {
        let mut a = EndpointAddr::new(self.id);
        if let Some(r) = &self.relais {
            a = a.with_relay_url(r.clone());
        }
        self.ips.iter().fold(a, |a, ip| a.with_ip_addr(SocketAddr::V4(SocketAddrV4::new(*ip, self.port))))
    }
}

fn taille_texte(adresses: usize) -> usize {
    BASE32_NOPAD.encode_len(FIXE + 4 * adresses)
}

/// L'identité de l'hôte qui a fait cette invitation : la même à chaque partie.
pub fn hote_de(invitation: &str) -> Option<String> {
    Invitation::lit(invitation).ok().map(|i| i.id.to_string())
}

/// Retrouve l'invitation dans un message collé, et la rend toute propre. `None` si elle est abîmée.
pub fn trouve_invitation(texte: &str) -> Option<String> {
    Invitation::lit(texte).ok().map(|i| i.texte())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exemple(n: u8) -> Invitation {
        Invitation {
            id: iroh::SecretKey::from_bytes(&[7; 32]).public(),
            code: nouveau_code(),
            relais: relais_connus().pop(),
            port: 50123,
            ips: (0..n).map(|i| Ipv4Addr::new(192, 168, 1, i)).collect(),
        }
    }

    #[test]
    fn aller_retour() {
        for n in [0, 1, 3, 15] {
            let i = exemple(n);
            assert_eq!(Invitation::lit(&i.texte()).unwrap(), i);
        }
        assert_eq!(exemple(1).texte().len(), 86);
    }

    #[test]
    fn dans_un_message() {
        let i = exemple(2);
        let t = i.texte();
        let moche: String = t.to_lowercase().chars().enumerate()
            .flat_map(|(n, c)| if n % 20 == 19 { vec![c, '\r', '\n', ' ', '>', '\u{200b}'] } else { vec![c] }).collect();
        for m in [format!("  {t}\n"), format!("« {t} »"), format!("\"{t}\""), format!("**{t}** viens on joue 2 heures"),
                  format!("allez viens sur canape-party : `{t}`, magne-toi"), format!("CANAPE-CANAPE-{t}"), moche] {
            assert_eq!(trouve_invitation(&m), Some(t.clone()), "{m}");
        }
    }

    #[test]
    fn abimee() {
        let t = exemple(2).texte();
        for n in 0..t.len() {
            let e = Invitation::lit(&t[..n]).unwrap_err().to_string();
            assert!(e.contains(if n < 7 { "pas une invitation" } else { "coupée" }), "{n} {e}");
        }
        // chaque caractère changé doit se voir
        for n in 7..t.len() {
            let mut b = t.clone().into_bytes();
            b[n] = if b[n] == b'A' { b'B' } else { b'A' };
            assert_eq!(trouve_invitation(std::str::from_utf8(&b).unwrap()), None);
        }
        for m in ["", "-", "canape", "canape-", "CANAPE-é", &"canape-".repeat(5000), &"\u{fffd}".repeat(3000)] {
            assert_eq!(trouve_invitation(m), None);
        }
    }

    #[test]
    fn le_code() {
        let c = nouveau_code();
        assert!(c.len() == 8 && c.bytes().all(|c| ALPHABET.contains(&c)));
        assert_ne!(c, nouveau_code());
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }
}
