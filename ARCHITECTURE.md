# Architecture Technique Cible v1.0 — `odv` (Open Document View)

> **Statut :** Architecture cible v1.0 (socle Blitz validé le 20 nov. 2026 ; cadrage ArtCraft & inspirations consolidé le 13 déc. 2026)  
> **Langage :** Rust pur (`odv-core` + `odv-ui`, `unsafe_code = "forbid"`)  
> **Licence cible :** `MIT OR Apache-2.0`  
> **Références associées :** [GEMINI.md](GEMINI.md), [ROADMAP.md](ROADMAP.md), [SOURCES_POTENTIELLES_ARTCRAFT.md](SOURCES_POTENTIELLES_ARTCRAFT.md)

---

## 1. Principes Directeurs & Découplage

1. **Source Unique Sémantique :** Un document `.odv` est un arbre sémantique pur (AST), sans mise en forme locale anarchique (*guard rails* : zéro `<div>`/`<span>` arbitraire, 1 à 3 polices max, échelle typographique modulaire).
2. **Séparation stricte `odv-core` / `odv-ui` :**
   - `odv-core` ne dépend **d'aucune** crate graphique (`blitz-*`, `winit`, `anyrender`, `egui`, `wgpu`) ni d'aucun binding C/C++. Toute la logique métier (AST, sélection unifiée, registre unique de commandes, Undo/Redo, mise en page unifiée, projecteurs de vues, `calc_model`, listes structurées, I/O `.odv`/interop, i18n, orthographe, micro-typographie) y vit.
   - `odv-ui` est une façade mince chargée du fenêtrage (`winit`), du rendu HTML/CSS (`blitz-dom` + `blitz-paint` + `anyrender_vello_cpu`), du chrome UI (*Document-First*), de la capture d'événements et du presse-papiers X11/Wayland.
3. **Zéro dépendance GTK, zéro dépendance Qt, zéro navigateur externe :** Fonctionne nativement sous X11 (y compris environnements légers type antiX) et Wayland.
4. **Internationalisation dès la ligne 1 :** Langue pivot anglaise stricte dans le code source (`odv-core` / `odv-ui`), traduction française active (`locales/fr.po` / Gettext) dès le premier jour.

---

## 2. Architecture Cible v1.0 du Workspace Cargo

Organisation en 4 couches étanches, en remplacement des fichiers monolithiques initiaux :

```text
odv/
├── Cargo.toml                  # Workspace Rust ([workspace.lints.rust] unsafe_code = "forbid")
├── crates/
│   ├── odv-core/               # Cœur métier pur (zéro UI, zéro C/C++)
│   │   ├── model/              # ast.rs, selection.rs (modèle unique), visibility.rs (RGPD), calc/{mod,types,formula,eval,project}.rs, lists.rs
│   │   ├── commands/           # Registre unique Command -> apply() atomique (mod, text, delete, formatting, rich_blocks, mindmap, navigation, tests)
│   │   ├── editor/             # État éditeur & historique (mod, runs, render, tests)
│   │   ├── layout/             # layout_block() UNIQUE + chasses AFM Helvetica/Liberation (Écran = PDF)
│   │   ├── projection/         # 5 projecteurs lecture seule : mindmap, document, epub, presentation, notes
│   │   ├── odt/                # Interop ODT (mod, export, import)
│   │   └── media.rs / format.rs / io... # format .odv (atomique POSIX, medias/), docx/epub/ods/xlsx/pdf, i18n, spell, typo
│   └── odv-ui/                 # Façade mince native Blitz + Winit
│       ├── app/                # Boucle winit (mod), OdvMediaNetProvider (media_net), sync_dom 3 niveaux (dom_sync), I/O (io_flow), actions (actions), tests
│       ├── input.rs            # Traduction clavier/souris/chrome -> odv_core::Command (zéro logique d'état parallèle)
│       ├── chrome.rs           # Barre d'outils fixe (+ insertion Media/Table/List/Calc), sélecteur 4 vues, inspecteur contextuel (Plume)
│       ├── dialogs.rs          # Dialogues fichiers asynchrones (zenity/kdialog/yad + prompt inline Blitz)
│       ├── print.rs            # Spouleur d'impression natif (craft-print / CUPS sans GTK)
│       └── clipboard.rs        # Instance arboard::Clipboard persistante (correctif X11)
├── styles/                     # Feuilles CSS standards (tokens.css, document.css, epub.css, presentation.css, mindmap.css)
├── locales/                    # Catalogue Gettext (pivot EN, fr.po)
└── tests/
    ├── fixtures/               # Fixtures de test versionnées dans Git (jamais à la racine)
    └── it/main.rs              # Binaire unique de tests de contrat + hostile-input sweep sur tous les parseurs
```

---

## 3. Socle UI Native : Blitz & Ergonomie *Document-First* (Plume)

### Acquis techniques Blitz (validés par banc d'essai le 20 nov. 2026)
- **Compilation sans `-dev` système :** via `fontique` avec `features = ["fontconfig-dlopen"]` (`libfontconfig.so.1` chargée dynamiquement).
- **Exécution sans GTK/Qt :** `ldd` limité à `libc`, `libm`, `libgcc_s`.
- **Moteur CPU par défaut :** `anyrender_vello_cpu` (`softbuffer_window_renderer` + `multithreading`), sans Vulkan requis.
- **Rendu & bascule CSS instantanée :** `Stylo` + `Taffy` + `Parley` gèrent le basculement dynamique des feuilles CSS sans latence.
- **Presse-papiers X11 (`arboard`) :** `odv-ui` maintient un `arboard::Clipboard` **persistant** sur toute la durée de vie de l'application (contournant la perte de propriété X11 de `blitz-shell`).
- **Édition sémantique :** pas de `contenteditable` ni de `<textarea>` ; frappes, raccourcis (`Ctrl+B`, `F3`, `/`) et clics sont traduits en `odv_core::Command`.

### Ergonomie *Document-First* (inspiration **Plume**)
- **Arrivée directe sur la feuille d'écriture :** titre en tête de document (`<h1>` unique), édition par blocs sobre (menu `/`, raccourcis Markdown, glisser-déposer de branches/blocs).
- **Inspecteur latéral droit repliable :** porte les métadonnées du document (`titre`, `auteur`, `langue`, gabarit) et les propriétés contextuelles du bloc actif (visibilité RGPD, note de branche, commentaire présentateur, édition autonome des blocs `Media`, `Table`, `StructuredList` et `Calc`) — sans modales bloquantes ni réglages locaux de couleurs/bordures.
- **Rendu des médias dans Blitz (`OdvMediaNetProvider`) :** résout les URLs `odv://local/medias/{id}.avif` vers le fallback PNG stocké dans `.odv` (ou décodé à la volée depuis l'AVIF pur Rust), assurant l'affichage natif des images en vues Document, Présentation et ePub.
- **Barre d'outils `position: fixed`** (sans `sticky` ni `backdrop-filter`, non supportés par Blitz 0.3.0-beta.4).

---

## 4. Anatomie du Fichier `.odv`

Archive ZIP standard (`mon_document.odv`), écrite de façon atomique (`.tmp` + `flush` + `sync_all` + `rename` après contrôle d'intégrité) :

- **`meta.json` :** Identité et cadre (version de schéma, titre, auteur, langue, 1 à 3 polices autorisées, gabarits A4/Letter, DL, 16:9 / portrait).
- **`document.json` :** AST sémantique pur :
  - *Ossature :* titres hiérarchiques (`h1`–`h5`), sauts explicites (`BreakTarget::Print` / `BreakTarget::Screen`), séparateurs ;
  - *Texte rédigé :* paragraphes (`p`), listes (`ul`/`ol`), citations (`blockquote`), encadrés typés (`aside`, ex. adresse fenêtre DL) ;
  - *En ligne :* fort, emphase, code, liens, variables dynamiques issues de `calc_model` (`{Marge.Total}`) ;
  - *Données & calculs :* tableaux sémantiques simples, **listes structurées typées** (mini-base de fiches), blocs **`calc_model`** à dimensions nommées ;
  - *Couche éditoriale & commentaires :* note de branche (Carte Mentale), **commentaires / notes présentateur** (antisèche de diffusion uniquement), statut éditorial (`Draft`, `Review`, `Done`), et portée de visibilité (`All`, `OnlyPrint`, `OnlyWeb`, `OnlyEpub`, `OnlySlide`, `OnlyMindMap`).
- **`styles/` :** Feuilles CSS standards directement éditables (`tokens.css`, `document.css`, `epub.css`, `presentation.css`, `mindmap.css`).
- **`medias/` :** Images/animations **AVIF** (+ fallback PNG statique et lien/QR code sur papier).

---

## 5. Matrice Complète des Vues (4 Vues Caméléon + Notes Présentateur)

Les projecteurs sont strictement **en lecture seule** : ils filtrent l'affichage sans jamais muter ni supprimer de nœuds dans l'AST en mémoire (hors purge physique RGPD explicite au moment d'un export public).

| Élément dans `.odv` | 1. Carte Mentale | 2. Document Paginé (A4/Letter, ODT, PDF) | 3. Livre Numérique (ePub 3) | 4. Écran / Présentation (16:9 & Portrait) | 4 bis. Notes Présentateur *(écran secondaire)* |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **Titres (`h1`–`h5`)** | **Oui** *(branches)* | **Oui** *(plan)* | **Oui** *(chapitres + sommaire)* | **Oui** *(titres d'écrans)* | **Oui** *(repères)* |
| **Listes à puces / numérotées** | **Optionnel** *(repliées/sous-branches)* | **Oui** | **Oui** | **Oui** *(points clés, apparitions progressives)* | **Oui** *(rappel)* |
| **Paragraphes rédigés (`p`)** | **Masqués** *(aperçu latéral)* | **Oui** *(corps de texte)* | **Oui** *(corps de texte)* | **Non** *(trop denses pour une diapo)* | **Oui** *(discours détaillé pour l'orateur)* |
| **Commentaires / Notes** | **Note de branche** *(volet/infobulle)* | **Non** *(jamais imprimés)* | **Non** | **Non** *(invisibles du public)* | **Oui** *(antisèche de diffusion)* |
| **Citations / Encadrés** | **Masqués** | **Oui** *(dont fenêtre DL)* | **Oui** | **Oui** si pertinent *(citation forte)* | **Oui** |
| **Tableaux / Listes typées / `calc_model`** | **Masqués** *(pastille seule)* | **Oui** *(tableaux complets)* | **Oui** *(tableaux ou fiches)* | **Oui** *(synthèse pivotée / fiches en portrait)* | **Oui** *(détails chiffrés)* |
| **Blocs `OnlyPrint` (RGPD)** | Badge cadenas | **Oui** | **Non** *(purgés)* | **Non** *(purgés physiquement à l'export HTML/PDF)* | Local uniquement *(purgés à l'export)* |

---

## 6. Données, Calculs (`calc_model`), Listes Typées & Sas `.xlsx`/`.ods`

Le modèle de données croise cinq inspirations complémentaires pour éviter de réinventer un tableur Excel complet tout en offrant plus de clarté :

- **Lotus Improv / Quantrix Modeller :** séparation stricte **Dimensions / Items / Formules globales / Vues pivotées** (`Marge = Revenus - Charges`, une seule formule par métrique au lieu de 1 000 copies de cellules).
- **Decipad *(open-source MIT)* :** cohabitation fluide entre texte narratif et blocs de calcul nommés, *broadcasting* sur les dimensions partagées, unités et insertion dynamique dans les paragraphes (`{Marge.Total}`).
- **Causal & Pigment :** formules lisibles par variables nommées et pivotage fluide des dimensions entre lignes, colonnes et filtres au niveau de la **projection** sans casser les formules.
- **Stockage creux (*sparse*) & graphe DAG :** représentation creuse en mémoire et graphe de dépendances acyclique (**DAG**) pour un recalcul incrémental limité aux nœuds dépendants.
- **Grist *(open-source Apache-2.0)* :** distinction nette entre matrices de calcul et **listes structurées typées** (1 ligne = 1 fiche, colonnes typées, filtres/tris/regroupements côté projection) stockées en JSON dans `document.json` (sans SQLite ni SGBD lourd), projetables en tableau (A4) ou en **fiches lisibles** (smartphone portrait / ePub) et utilisables comme source d'agrégats pour `calc_model`.

### Stratégie d'import `.xlsx` / `.ods` (Option C hybride — sas type assistant CSV)
1. **Détection multi-tableaux par feuille :** repérage des tables structurées nommées (`<tablePart>` `.xlsx`, plages `.ods`) et des îlots contigus pour laisser l'utilisateur cocher le ou les tableaux à importer.
2. **3 destinations explicites par tableau sélectionné :**
   - *Tableau sémantique simple* (valeurs calculées figées, zéro moteur Excel) ;
   - *Liste structurée typée* (enregistrements filtrables/triables en tableau ou fiches) ;
   - *Bloc `calc_model` (Lotus Improv)* par promotion assistée lorsque le tableau est régulier (confirmation utilisateur des dimensions nommées et formules globales).

---

## 7. Briques Externes Réutilisées — Écosystème ArtCraft (`storytold`, `MIT OR Apache-2.0`)

Toutes les briques retenues ci-dessous proviennent de l'organisation GitHub [`storytold`](https://github.com/storytold) (`MIT OR Apache-2.0`), intégrées avec `default-features = false` et un commit exact (`rev = "<sha>"`) pour garantir zéro `egui` et zéro dépendance C/C++ (détails dans [SOURCES_POTENTIELLES_ARTCRAFT.md](SOURCES_POTENTIELLES_ARTCRAFT.md)). Note de verrouillage : `odv` épingle `craft-libs@835edd54`, tandis que `gridcraft@0a714912` tire transitivement `craft-libs@842aedc3` dans `Cargo.lock` tant qu'une montée conjointe ou un *vendoring* n'est pas effectué.

| Domaine `odv` | Brique ArtCraft retenue | Ce qu'elle évite de développer |
| :--- | :--- | :--- |
| **ePub 3 (Vue 3)** | `craft-epub` (`craft-libs`) | Conteneur OCF ZIP, manifeste, `spine`, navigation EPUB 2/3. |
| **ODT *round-trip* (Phase 4)** | `craft-odf` (`craft-libs`) | Conteneur ZIP ODF (`mimetype`, `manifest.xml`), documents plats. |
| **Sas `.docx` (Phase 4)** | `craft-docx` + `craft-opc` + `craft-wordmodel` (`craft-libs`) | Parsing OOXML vers modèle intermédiaire filtrable avant injection AST. |
| **Import `.ods` / `.xlsx` (Phase 4/5)** | `craft-ods` (`craft-libs`) + `gridcraft/crates/xlsx` | Lecture des classeurs `.ods`/`.ots` et `.xlsx` (tables, plages, valeurs). |
| **Interop `.pptx` & transitions** | `craft-pptx` + `craft-drawingml` (`craft-libs`) ; `deckcraft/crates/model/src/anim.rs` | Lecture/écriture `.pptx` si souhaitée ; catalogue de ~48 transitions et ~64 animations à traduire en CSS (sans reprendre `render` ni les templates X/Y). |
| **Formules & formats numériques** | Couches **L0/L1 de `gridcraft`** (`numfmt`, `math`, `functions`, grammaire de `formula`) | Formats numériques Excel et **500+ fonctions** (`LET`, `LAMBDA`, `MAP`, `REDUCE`, `SCAN`…) branchées sur les dimensions nommées d'`odv`. |
| **Texte, PDF, Impression, Médias** | `craft-text` (`hypher`), `craft-pdf` (`krilla`, à évaluer), `craft-print` (CUPS sans GTK), `craft-image-codecs` (AVIF pur Rust), `craft-dialogs` (sous réserve repli X11/antiX) | Césure multilingue, spooler CUPS natif sans GTK/Qt, encodage/décodage AVIF pur Rust. |

### Briques explicitement écartées
- **`ui-egui`, `craft-ui`, `gpu-wgpu`, `deckcraft/crates/render`, `apps/deckcraft` :** incompatibles ou redondants avec `Blitz` + `anyrender_vello_cpu` (et `cpal`/ALSA).
- **Templates DrawingML X/Y de `deckcraft` :** sans intérêt pour le *reflow* sémantique (y compris portrait mobile), géré nativement par `Blitz` + CSS.
- **`craft-font-subset` :** tire `harfbuzz-subset-sys` (binding C/C++).
- **`gridcraft/crates/engine` (et `gridcraft-model` comme moteur de calcul) :** modèle adressé `A1:B14`, incompatible avec les dimensions nommées Lotus Improv (`gridcraft-model` n'est utilisé qu'en DTO de lecture seule retourné par `gridcraft-xlsx` dans le sas d'import `.xlsx`).
- **`storytold/artcraft` :** lanceur IA générative hors périmètre.

---

## 8. Garde-fous d'Intégrité & Anti-Perte de Données

Hérités des audits internes et des leçons du projet *TiMonde* :
1. **Avertissement à la fermeture (`dirty == true`) :** aucune perte silencieuse sur `Échap` ou fermeture de fenêtre ; sauvegarde `Ctrl+S` atomique POSIX (`.tmp` + `flush` + `sync_all` + `rename` après contrôle d'intégrité de l'archive `.odv`).
2. **Isolation projection vs AST :** aucun filtre de vue ni aucune classe de visibilité (`.only-print`, `.only-web`, `.only-epub`) ne mute l'AST en mémoire.
3. **Cloisonnement RGPD à la fusion :** une fusion multi-blocs ne doit jamais élargir la visibilité d'un bloc restreint (`OnlyPrint` ne devient jamais `All`).
4. **Source unique de mise en page (`layout_block`) :** métriques partagées entre écran, pagination et PDF (chasses AFM Helvetica/Liberation Sans), éliminant toute dérive entre aperçu et impression.
