//! Les reglages de l'hote, comme chez Parsec. Gardes dans le carnet ; ce qui est absurde redevient normal.
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Regles {
    /// Mb/s en tout pour les invites lointains ; 0 = automatique
    pub debit: u32,
    pub places: usize,
    pub amis_seuls: bool,
    /// minutes sans toucher a rien avant d'etre retire ; 0 = jamais
    pub inactif: u64,
    /// kb/s
    pub son: u32,
    pub h264: bool,
    /// le jeu voit des manettes PS4 au lieu de manettes Xbox
    pub ps4: bool,
}

impl Regles {
    pub fn lit(v: &Value) -> Self {
        let n = |c: &str, permis: &[u64], sinon: u64| v[c].as_u64().filter(|x| permis.contains(x)).unwrap_or(sinon);
        Regles {
            debit: n("debit", &[10, 20, 30, 50, 100, 200, 300], 0) as u32,
            places: n("places", &[1, 2, 3], 4) as usize,
            amis_seuls: v["amis_seuls"] == true,
            inactif: n("inactif", &[10, 30, 60], 0),
            son: n("son", &[64, 256], 128) as u32,
            h264: v["h264"] == true,
            ps4: v["ps4"] == true,
        }
    }
    pub fn json(&self) -> Value {
        json!({"debit": self.debit, "places": self.places, "amis_seuls": self.amis_seuls, "inactif": self.inactif, "son": self.son,
            "h264": self.h264, "ps4": self.ps4})
    }
}

/// La part maximum de chacun pour que le total tienne : qui a besoin de moins laisse le reste aux autres.
pub fn part(total: f64, mut besoins: Vec<f64>) -> f64 {
    besoins.sort_by(f64::total_cmp);
    let (mut reste, mut n) = (total, besoins.len());
    for b in besoins {
        if b * n as f64 > reste {
            return reste / n as f64;
        }
        reste -= b;
        n -= 1;
    }
    f64::MAX
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bornes_et_parts() {
        let d = Regles::lit(&Value::Null);
        assert_eq!(d, Regles { debit: 0, places: 4, amis_seuls: false, inactif: 0, son: 128, h264: false, ps4: false });
        assert_eq!(Regles::lit(&json!({"debit": -3, "places": 99, "son": 1e9, "inactif": "x", "ps4": "oui"})), d);
        let r = Regles { debit: 50, places: 2, amis_seuls: true, inactif: 30, son: 256, h264: true, ps4: true };
        assert_eq!(Regles::lit(&r.json()), r);
        assert_eq!(part(30., vec![20., 20., 20.]), 10.);
        assert_eq!(part(30., vec![20., 4., 20.]), 13.);
        assert_eq!(part(100., vec![20., 20.]), f64::MAX);
        assert_eq!(part(10., vec![]), f64::MAX);
    }
}
