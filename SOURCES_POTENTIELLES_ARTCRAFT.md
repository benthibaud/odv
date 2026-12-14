# Sources Potentielles — Écosystème ArtCraft (`storytold`) pour `odv`

> **Date d'inventaire :** 13 décembre 2026 (initialisé le 27 novembre 2026)  
> **Origine :** Organisation GitHub [`storytold`](https://github.com/storytold) (`craft-libs`, `wordcraft`, `gridcraft`, `deckcraft`, `designcraft`, `pdfcraft`)  
> **Licence :** **`MIT OR Apache-2.0`** (`LICENSE-MIT` + `LICENSE-APACHE`, `license.workspace = true`), 100 % compatible avec `odv` en `MIT OR Apache-2.0` (conserver le copyright MIT, et le fichier `NOTICE` si Apache-2.0 est retenue ; vérifier le `LICENSE` de chaque dépôt lors de l'épinglage `rev`).

---

## 1. Constat d'ensemble

Le dépôt principal `storytold/artcraft` contient surtout les clients d'API IA générative et le lanceur desktop. En revanche, les briques Rust pures les plus utiles pour **`odv`** se trouvent dans la bibliothèque partagée **`storytold/craft-libs`** (incluant `craft-pptx` et `craft-ods`) et dans les dépôts applicatifs **`storytold/wordcraft`**, **`storytold/gridcraft`** et **`storytold/deckcraft`**.

L'ensemble cible précisément le cœur métier d'`odv-core` (formats bureautiques, ePub, PDF, césure, impression, formules) sans imposer `egui` ni `wgpu` si l'on désactive les features UI. À noter que `gridcraft` applique déjà `unsafe_code = "forbid"` et une séparation stricte en couches (L0 → L7).

---

## 2. Briques retenues (alignées sur `ROADMAP.md`)

| Brique / Crate | Dépôt & Chemin | Phase `odv` | Ce qu'elle apporte | Niveau d'intérêt & Vigilance |
| :--- | :--- | :--- | :--- | :--- |
| **`craft-epub`** | `storytold/craft-libs` (`crates/epub`) | **Phase 3.4** (ePub 3) | Lecture (EPUB 2/3) et écriture (EPUB 3 reflowable & fixed layout) : conteneur OCF ZIP, manifeste, `spine`, navigation, lectures bornées. | **Prioritaire.** Dépendances très sobres (`craft-xml`, `craft-zip`, `thiserror`). |
| **`craft-odf`** | `storytold/craft-libs` (`crates/odf`) | **Phase 4** (`.odt`) | Conteneur ZIP ODF (`mimetype`, `manifest.xml`), documents plats, chiffrement ODF 1.3 optionnel, feature `text` branchée sur `craft-wordmodel`. | **Prioritaire.** Idéal pour l'export et le *round-trip* `.odt`. |
| **`craft-ods`** | `storytold/craft-libs` (`crates/ods`) | **Phase 4 / 5** (`.ods`) | Lecture des tableurs OpenDocument (`.ods`/`.ots`) sur `craft-odf` : tables, lignes/colonnes répétées, cellules fusionnées, formules en texte. | **Utile** si import/interop tableur `.ods` souhaité. |
| **`craft-docx` + `craft-opc` + `craft-wordmodel`** | `storytold/craft-libs` (`crates/docx`, `wordmodel`) | **Phase 4** (`.docx`) | Lecture/écriture OOXML WordprocessingML vers un modèle intermédiaire (`craft-wordmodel`) filtrable avant injection dans l'AST sémantique `odv-core`. | **Prioritaire.** Parfait pour le sas de décontamination `.docx`. |
| **`craft-pptx` + `craft-drawingml` + `craft-opc`** | `storytold/craft-libs` (`crates/pptx`, `drawingml`) | **Phase 4 / Vue Présentation** | Lecture/écriture `.pptx` en types Rust `serde` purs : slides, *masters*, thèmes, formes, tableaux, graphiques, transitions et animations. | **Utile** uniquement si interop import/export `.pptx` souhaitée. |
| **`deckcraft-model` (`anim.rs`)** | `storytold/deckcraft` (`crates/model`) | **Vue Présentation** | Catalogue en Rust pur (~48 transitions : *fade, push, morph, page-curl*… et ~64 effets d'animation + durées) sans `egui`. | **Référence / schéma** à traduire en transitions CSS dans `odv` (aucun avantage pour le *reflow* portrait mobile face à `Blitz` + CSS). |
| **`craft-pdf`** | `storytold/craft-libs` (`crates/pdf`) | **Phase 2.5 / 3** (PDF) | Encapsule `krilla` (Rust pur) pour la génération PDF (features `write`, `write-simple-text`, `write-svg`). | **À évaluer** face au générateur PDF actuel d'`odv-core`. |
| **`craft-print`** | `storytold/craft-libs` (`crates/print`) | **Phase 3** (Impression) | Spooler PDF système natif : **CUPS** sous Linux et impression Windows, **sans** `egui` (en laissant la feature `ui` désactivée). | **Utile** pour imprimer directement sans GTK/Qt. |
| **`craft-text`** | `storytold/craft-libs` (`crates/text`) | **Phase 2.5** (Césure & texte) | Césure multilingue via `hypher` (Rust pur), `unicode-linebreak`, `unicode-segmentation`, `unicode-bidi` (sans feature `ui`). | **Utile** pour fiabiliser césure et métriques de lignes. |
| **`craft-image-codecs`** | `storytold/craft-libs` (`crates/image-codecs`) | **Phase 4** (Médias AVIF) | Codecs raster bornés en mémoire : encodage AVIF (`ravif`/`rav1e`) et décodage AV1 pur Rust (`avif-decode` via `craft-video/av1-decode`). | **Utile** pour le pipeline médias AVIF + fallback PNG. |
| **`craft-dialogs`** | `storytold/craft-libs` (`crates/dialogs`) | **Phase 2.5** (`Ctrl+S`) | Requêtes de dialogues fichiers asynchrones via `rfd` (`xdg-portal`) sans bloquer la boucle `winit` (sans feature `ui`). | **Sous réserve :** vérifier le repli sur **antiX / X11** sans `xdg-desktop-portal`. |
| **`gridcraft-numfmt` (L0) + `gridcraft-formula` / `functions` / `math` (L1) + `gridcraft-calc` (L2) + `craft-sheet`** | `storytold/gridcraft` & `craft-libs/crates/sheet` | **Phase 5** (`calc_model`) | Lexer/parseur (séparateurs localisés FR/EN), **500+ fonctions** (`LET`, `LAMBDA`, `MAP`, `REDUCE`, `SCAN`, tableaux dynamiques), graphe de dépendances et formats numériques Excel en Rust pur. | **Très fort gain en L0/L1 :** réutiliser `numfmt`, `math`, `functions` et la grammaire de `formula` en branchant la résolution sur les dimensions nommées (Lotus Improv) d'`odv`, plutôt que le moteur de grille `A1:B14`. |
| **`wordcraft-layout`** | `storytold/wordcraft` (`crates/layout`) | **Phase 2.5** (Référence) | Shaping, coupure de lignes, pagination, en-têtes/pieds de page, tableaux et *hit-testing* en Rust pur. | **Référence d'architecture** uniquement (`odv` conserve `Blitz` / `Parley`). |

---

## 3. Briques explicitement écartées (cohérence low-tech & `odv`)

- **`ui-egui`, `craft-ui`, `gpu-wgpu` :** incompatibles avec le socle validé d'`odv-ui` (`Blitz` + `anyrender_vello_cpu`), qui vise le fonctionnement sur machines modestes sans Vulkan requis.
- **`craft-font-subset` :** dépend de `harfbuzz-subset-sys` (binding C/C++ natif), contraire à la discipline zéro dépendance C d'`odv-core` (préférer `krilla` / `skrifa` / `write-fonts` en Rust pur si un sous-ensemblage de polices est nécessaire).
- **`deckcraft/crates/render`, `apps/deckcraft` et modèles DrawingML X/Y :** `render` est redondant avec `Blitz`, `apps/deckcraft` tire `cpal`/ALSA, et les templates DrawingML à coordonnées absolues X/Y sont incompatibles avec la projection CSS sémantique d'`odv` (y compris pour l'affichage portrait mobile).
- **`gridcraft/crates/model` & `engine` en bloc :** conçus autour d'une grille adressée Excel (`A1:B14`, `OFFSET`, `INDIRECT`) ; ne pas les importer tels quels face au modèle Lotus Improv à dimensions nommées d'`odv`.
- **`storytold/artcraft` (dépôt principal) :** orienté clients API IA générative (Midjourney, Sora, Fal, etc.), hors périmètre d'`odv`.

---

## 4. Règles d'intégration recommandées dans `odv`

1. **Épinglage strict :** les crates `storytold/craft-libs` n'étant pas publiées sur `crates.io`, toute intégration via Git doit épingler un commit exact (`rev = "<sha>"`) et spécifier `default-features = false` pour ne jamais tirer `egui` ni de dépendances système.
2. **Isolation `odv-core` :** aucune crate importée dans `odv-core` ne doit introduire de dépendance graphique ou C/C++.
3. **Vendoring / extraction ciblée :** si une crate de `craft-libs` tire trop de sous-crates internes du monorepo, privilégier l'extraction ciblée du module utile en respectant la double licence `MIT OR Apache-2.0` (conserver le copyright MIT, et le fichier `NOTICE` si Apache-2.0 est retenue).
4. **Tests de contrat :** toute intégration doit être validée par un test de contrat dans `cargo test --workspace` avant passage à la phase suivante.
