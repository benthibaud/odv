# GEMINI.md — Règles & Architecture du Projet `odv`

> Ce fichier complète les règles globales utilisateur (`~/.gemini/config/GEMINI.md` et `rules/`) pour le dépôt `odv`. Il reste volontairement concis pour préserver le budget de contexte.

---

## 1. Architecture & Cartographie d'`odv`

- **Workspace Rust frugal (`Cargo.toml`) :**
  - `crates/odv-core` : cœur métier pur (AST sémantique, curseur/sélection, historique Undo/Redo, format ZIP `.odv`, micro-typographie, AutoTextes, exports/imports, `calc_model`, i18n). **Zéro UI, zéro dépendance graphique, zéro binding C/C++.**
  - `crates/odv-ui` : façade mince chargée du fenêtrage (`winit`), du rendu HTML/CSS (`Blitz` + `anyrender_vello_cpu`), du presse-papiers X11/Wayland persistant et de la traduction des événements vers `odv-core`. **Zéro GTK, zéro Qt, zéro navigateur externe.**
- **Source unique sémantique (`.odv`) :** archive ZIP (`meta.json`, `document.json`, `styles/*.css`, `medias/`) projetée sur 4 vues caméléon :
  1. Carte mentale (`h1`–`h5` + notes non imprimées)
  2. Document paginé / ODT (A4/Letter, DL, PDF imprimable)
  3. Livre numérique (ePub 3)
  4. Écran / Présentation (16:9 / portrait, HTML autonome avec purge physique RGPD des blocs `.only-print`)
- **Documents de référence à consulter avant toute action :**
  - `NOTES_CADRAGE.md`, `ARCHITECTURE.md`, `ROADMAP.md`
  - `SOURCES_POTENTIELLES_ARTCRAFT.md` (briques Rust externes réutilisables)

---

## 2. Règles Techniques Non Négociables (RFC 2119)

1. **Étanchéité stricte des couches (`NE DOIT PAS`) :** `odv-core` NE DOIT dépendre d'aucune crate graphique (`blitz-*`, `winit`, `anyrender`, `egui`, `wgpu`) ni d'aucun binding C/C++.
2. **Registre unique de commandes (`DOIT`) :** toute mutation d'état déclenchée depuis l'UI (clavier, souris, bouton, menu) DOIT passer par une commande métier unique dans `odv-core` — zéro logique d'état parallèle dans `odv-ui`.
3. **Zéro faux succès (`NE DOIT PAS`) :** NE DOIT JAMAIS présenter une fonctionnalité partielle, non supportée ou simulée comme un succès (en UI, CLI ou rapport). Tout manque ou limite DOIT être signalé explicitement.
4. **Qualité compilateur & sécurité (`DOIT` / `NE DOIT PAS`) :**
   - `unsafe_code = "forbid"` au niveau du workspace.
   - Zéro `unwrap()` / `panic!` dans le code hors tests.
5. **Discipline de tests (`DOIT` / `NE DOIT PAS`) :**
   - Tester des **invariants et relations comportementales** (jamais des timings fragiles ou constantes arbitraires).
   - Privilégier un seul binaire de tests d'intégration par crate (`tests/it/main.rs`) pour limiter le temps de link sur machine modeste.
   - Toute correction de crash sur un parseur (`.odv`, `.odt`, `.docx`, `.xmind`, `.mm`) DOIT ajouter l'entrée fautive dans un *hostile-input sweep*.
6. **Intégrité & anti-perte de données (`DOIT` / `NE DOIT PAS`) :**
   - **Avertissement à la fermeture (`dirty == true`) :** confirmer avant toute fermeture de fenêtre ou changement de document si l'AST comporte des modifications non enregistrées.
   - **Isolation projection vs AST :** les 4 vues caméléon et les classes de visibilité (`.only-print`, `.only-web`, `.only-epub`) filtrent uniquement la projection et NE DOIVENT JAMAIS muter ni supprimer de nœuds de l'AST en mémoire (hors purge physique explicite à l'export HTML autonome).
   - **Contrôle d'intégrité avant écriture :** vérifier la validité de l'archive `.odv` avant le `rename` atomique (en complément de l'écriture atomique POSIX) pour ne jamais écraser un document sain par un fichier vide ou tronqué.
7. **Internationalisation (`DOIT`) :** langue pivot anglaise stricte dans le code source (zéro chaîne française en dur dans le code) ; traduction française active dans `locales/fr.po`, vérifiée automatiquement par le test de contrat i18n dans `tests/it/main.rs`.
8. **Sources externes (`DEVRAIT`) :** avant d'implémenter un parseur ou exporteur (ePub, ODT, DOCX, PDF, AVIF, formules), évaluer les briques recensées dans `SOURCES_POTENTIELLES_ARTCRAFT.md` (`default-features = false`, commit `rev` épinglé).
9. **Hygiène dépendances & licences (`DOIT`) :** lors de tout ajout ou montée de dépendance, vérifier l'absence de doublons de versions/révisions (`Cargo.lock` / `cargo tree -d`) et maintenir `NOTICE` à jour.
10. **Modularité des fichiers (`DEVRAIT`) :** éviter de dépasser ~1 200 lignes hors tests par fichier source ; découper les nouveaux domaines en sous-modules.

---

## 3. Commandes de Validation (après modification)

- `cargo fmt --all --check`
- `cargo clippy --workspace --all-targets -- -D warnings`
- `cargo test --workspace`

---

## 4. Discipline de Session & Quota

- **Une session = une tâche bornée :** ne pas empiler plusieurs chantiers sans lien dans la même conversation.
- **Utiliser `/clear` entre deux tâches :** dès qu'une tâche est terminée et vérifiée, rappeler à l'utilisateur d'exécuter `/clear` avant d'entamer la suivante.
