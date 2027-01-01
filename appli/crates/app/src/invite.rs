//! Cote invite : ce qui arrive du reseau va tel quel a l'interface, et l'inverse pour les commandes.
use std::time::Duration;

use canape_net::{DeHote, Invite};
use serde_json::{Value, json};

use crate::carnet::{Fiche, ajoute, propre};
use crate::maj;
use crate::serveur::{Fenetre, Ui, genre};
use crate::sys::Eveil;

/// None = la fenetre est fermee, Some = retour a l'accueil.
pub async fn session(ui: &mut Ui, demande: &Value) -> Option<()> {
    let nom = demande["nom"].as_str().unwrap_or("").to_string();
    let carnet = ui.ctx.carnet.lit();
    // un canape ou on est enregistre : on a garde son adresse, et il nous reconnait
    let connu = demande["canape"].as_str().and_then(|q| carnet.canapes.iter().find(|f| f.qui == q));
    let texte = connu.map_or(demande["invitation"].as_str().unwrap_or(""), |f| &f.invitation);
    let connu = connu.is_some();
    let Some(invitation) = canape_net::trouve_invitation(texte) else {
        ui.out.json(json!({"type": "refus", "texte": "Ce n'est pas une invitation Canapé. Copie tout le message de ton pote."}));
        return Some(());
    };
    let local = ui.ctx.options.local;
    let essai = tokio::time::timeout(Duration::from_secs(25), Invite::rejoint_en(&invitation, &nom, local, carnet.invite, &maj::moi().version, connu));
    tokio::pin!(essai);
    let mut want = None;
    let (lien, mut rx) = loop {
        tokio::select! {
            r = &mut essai => match r {
                Ok(Ok(x)) => break x,
                Ok(Err(_)) if connu => { ui.out.json(json!({"type": "refus", "texte": "Son canapé n'est pas ouvert pour l'instant."})); return Some(()) }
                Ok(Err(e)) => { ui.out.json(json!({"type": "refus", "texte": format!("{e}")})); return Some(()) }
                Err(_) => { ui.out.json(json!({"type": "refus", "texte": "Pas de réponse. Ton pote a peut-être fermé son canapé."})); return Some(()) }
            },
            v = ui.recoit() => {
                let v = v?;
                if ui.commun(&v) { continue }
                match genre(&v) { "quitter" => return Some(()), "want" => want = Some(v), _ => {} }
            }
        }
    };
    let _eveil = Eveil::new();
    let qui = canape_net::hote_de(&invitation).unwrap_or_default();
    let mut chez = String::new(); // le nom de l'hote, s'il garde ses potes
    // ce que donne le telechargement : un pourcentage, puis la fin
    let (avance, mut suite) = tokio::sync::mpsc::unbounded_channel::<Result<usize, anyhow::Result<()>>>();
    let mut telecharge = false;
    let mut tic = tokio::time::interval(Duration::from_secs(1));
    let fin = loop {
        tokio::select! {
            m = rx.recv() => match m {
                Some(DeHote::Entre) => {
                    ui.ctx.carnet.change(|c| c.derniere = invitation.clone());
                    if let Some(w) = &want { lien.json(w) }
                }
                Some(DeHote::Json(v)) if matches!(genre(&v), "chez" | "ami") => {
                    if genre(&v) == "chez" {
                        chez = Some(propre(v["nom"].as_str().unwrap_or(""))).filter(|n| !n.is_empty()).unwrap_or("ton pote".into());
                        if let Some(n) = v["version"].as_str().filter(|n| maj::plus_recente(n)) {
                            ui.out.json(json!({"type": "maj", "etat": "dispo", "version": n}));
                        }
                    }
                    let on = v["on"] == true && !chez.is_empty();
                    ui.ctx.carnet.change(|c| if on {
                        ajoute(&mut c.canapes, Fiche { qui: qui.clone(), nom: chez.clone(), invitation: invitation.clone(), debit: 0 });
                    } else {
                        c.canapes.retain(|f| f.qui != qui);
                    });
                    ui.out.json(json!({"type": "ami", "on": on, "nom": chez, "neuf": genre(&v) == "ami"}));
                }
                Some(DeHote::Refuse(_)) if connu => {
                    ui.ctx.carnet.change(|c| c.canapes.retain(|f| f.qui != qui));
                    ui.out.json(json!({"type": "refus", "texte": "Il ne t'a plus dans ses potes enregistrés. Demande-lui une invitation."}));
                    break Some(());
                }
                Some(DeHote::Refuse(t)) => { ui.out.json(json!({"type": "refus", "texte": t})); break Some(()) }
                Some(DeHote::Json(v)) => if matches!(genre(&v), "entre" | "roster" | "status" | "image" | "kbm" | "vibre") { ui.out.json(v) },
                Some(DeHote::Video(b)) => if !ui.out.video(b) { lien.image_cle() },
                Some(DeHote::Son(b)) => ui.out.leger(b),
                Some(DeHote::Coupe(t)) => { ui.out.json(json!({"type": "coupe", "texte": t})); break Some(()) }
                None => { ui.out.json(json!({"type": "coupe", "texte": "La connexion est coupée."})); break Some(()) }
            },
            Some(a) = suite.recv() => match a {
                Ok(pc) => ui.out.json(json!({"type": "maj", "etat": "cours", "pc": pc})),
                Err(Ok(())) => {
                    ui.out.json(json!({"type": "maj", "etat": "pret"}));
                    lien.ferme().await;
                    (ui.ctx.fenetre)(Fenetre::Relance);
                    return Some(());
                }
                Err(Err(e)) => {
                    telecharge = false;
                    ui.out.json(json!({"type": "maj", "etat": "erreur", "texte": format!("{e}")}));
                }
            },
            _ = tic.tick() => if let Some(l) = lien.lien() {
                ui.out.json(json!({"type": "lien", "rtt": l.rtt_ms.round(), "direct": l.direct, "mbps": l.mbps}));
            },
            v = ui.recoit() => {
                let Some(v) = v else { break None };
                if ui.commun(&v) { continue }
                match genre(&v) {
                    "input" => {
                        let e = &v["e"];
                        if matches!(e["t"].as_str(), Some("g" | "gx")) { lien.manette(e) } else { lien.json(&v) }
                    }
                    "want" => { lien.json(&v); want = Some(v) }
                    "stats" => lien.json(&v),
                    "image_cle" => lien.image_cle(),
                    "maj" if !telecharge => {
                        telecharge = true;
                        let (lien, avance) = (lien.clone(), avance.clone());
                        tokio::spawn(async move {
                            let r = async {
                                let pc = |n: usize, total: usize| { let _ = avance.send(Ok(n * 100 / total.max(1))); };
                                let neuf = lien.telecharge(pc).await.map_err(|_| anyhow::anyhow!("La mise à jour n'est pas arrivée. Réessaie."))?;
                                tokio::task::spawn_blocking(move || maj::installe(&neuf)).await?
                            }.await;
                            let _ = avance.send(Err(r));
                        });
                    }
                    "quitter" => break Some(()),
                    _ => {}
                }
            }
        }
    };
    lien.ferme().await;
    fin
}
