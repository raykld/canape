//! Les essais de code. Une identité iroh se change gratuitement, donc bloquer par identité ne suffit pas ;
//! mais bloquer tout le monde après 5 erreurs permettrait à n'importe qui de fermer la porte aux potes.
//!
//! Le compromis :
//! - par identité : 5 erreurs, puis 1 minute de refus, même avec le bon code ;
//! - pour tout le monde : après 5 erreurs dans la minute, les codes passent au guichet un par un, toutes les
//!   demi-secondes. Un vrai invité attend quelques secondes au pire, et celui qui essaie au hasard a droit à
//!   170 000 codes par jour sur 850 milliards.

use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

const ESSAIS: usize = 5;
const PUNITION: Duration = Duration::from_secs(60);
pub const GUICHET: Duration = Duration::from_millis(500);

/// Une identite : une cle iroh, ou une adresse pour ceux qui viennent par le web.
pub struct Freins<K> {
    par_identite: HashMap<K, (usize, Instant)>,
    rates: VecDeque<Instant>,
}

impl<K> Default for Freins<K> {
    fn default() -> Self {
        Freins { par_identite: HashMap::new(), rates: VecDeque::new() }
    }
}

impl<K: std::hash::Hash + Eq> Freins<K> {
    pub fn bloque(&self, id: &K, t: Instant) -> bool {
        self.par_identite.get(id).is_some_and(|&(n, quand)| n >= ESSAIS && t - quand < PUNITION)
    }

    /// Faut-il passer au guichet, un par un ?
    pub fn guichet(&self, t: Instant) -> bool {
        self.rates.iter().filter(|&&r| t - r < PUNITION).count() >= ESSAIS
    }

    pub fn rate(&mut self, id: K, t: Instant) {
        self.par_identite.retain(|_, (_, quand)| t - *quand < PUNITION);
        self.par_identite.entry(id).and_modify(|e| *e = (e.0 + 1, t)).or_insert((1, t));
        self.rates.push_back(t);
        while self.rates.len() > ESSAIS {
            self.rates.pop_front();
        }
    }

    pub fn oublie(&mut self, id: &K) {
        self.par_identite.remove(id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cinq_essais() {
        let (mut f, t) = (Freins::default(), Instant::now());
        let id = |n: u8| iroh::SecretKey::from_bytes(&[n; 32]).public();
        let s = Duration::from_secs;
        for i in 0..5 {
            assert!(!f.bloque(&id(1), t) && !f.guichet(t));
            f.rate(id(1), t + s(i));
        }
        assert!(f.bloque(&id(1), t + s(5)) && f.guichet(t + s(5)));
        assert!(!f.bloque(&id(2), t + s(5)), "les autres passent toujours");
        assert!(f.bloque(&id(1), t + s(63)) && !f.bloque(&id(1), t + s(65)));
        assert!(!f.guichet(t + s(65)));
        f.rate(id(1), t + s(70));
        assert!(!f.bloque(&id(1), t + s(70)), "on repart de zéro");
        // une identité par essai : la mémoire ne gonfle pas sans fin
        (0..200).for_each(|i| f.rate(id(i), t + s(100 + i as u64)));
        assert!(f.par_identite.len() <= 61 && f.rates.len() == 5);
    }
}
