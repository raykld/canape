# Canapé

Jouer à 5 à distance (l'hôte et 4 potes), comme sur le même canapé. L'hôte partage son écran et le son du jeu, chacun joue avec sa manette.

**[Télécharger Canape.exe](https://github.com/raykld/canape/releases/latest/download/Canape.exe)** (Windows 10 ou 11, 64 bits)

- Un seul fichier, rien à installer, pas besoin d'être administrateur pour rejoindre.
- L'hôte clique sur « Créer le canapé » et envoie l'invitation. Les autres la collent.
- Les nouvelles versions sont proposées dans l'appli, et vérifiées avec une signature.
- Un pote sans l'appli peut jouer depuis son navigateur, avec un lien web.

Chez l'hôte : une carte NVIDIA, et le pilote [ViGEmBus](https://github.com/nefarius/ViGEmBus/releases) pour les manettes des potes. `cloudflared` en plus pour le lien web.

Windows peut afficher un avertissement au premier lancement, parce que l'appli n'a pas de certificat payant : « Informations complémentaires », puis « Exécuter quand même ».

## Le code
Tout est dans `appli/` (Rust, interface en WebView2). L'architecture est expliquée dans [CONTRAT.md](appli/CONTRAT.md). Compiler : `cargo build --release -p canape` dans `appli/`.

Les bibliothèques utilisées et leurs licences : [LICENCES-TIERCES.txt](LICENCES-TIERCES.txt).
