# Feuille de Route — `odv` (Open Document View)

> **Dernière mise à jour :** 14 déc. 2026 (Stabilisation v1.0)  
> **Prérequis validé :** Banc d'essai Blitz (`scratch/temp/blitz-poc/`) réussi sur X11 avec `vello_cpu`.  
> **Sources Rust potentielles :** Voir [SOURCES_POTENTIELLES_ARTCRAFT.md](file:///media/ben/Amovible/Antigravity/profile/antigravity/scratch/odv/SOURCES_POTENTIELLES_ARTCRAFT.md) (briques `storytold/craft-libs`, `wordcraft`, `gridcraft`, `deckcraft` pour Phases 2.5, 3, 4 et 5).

---

## Protocole de Validation du Chemin Critique (Règle Transversale)
Pour chaque décision structurante à fort impact (« effet papillon ») :
1. **Options avant codage :** comparer les pistes possibles et leur impact sur les 4 vues et l'interopérabilité.
2. **Tests de contrat :** écrire des tests automatisés vérifiant les invariants métier (PASS/FAIL) avant de passer à la phase suivante.
3. **Non-régression :** maintenir l'intégralité des tests de contrat au vert dans `cargo test --workspace`.

---

## Phase 0 — Socle & Gouvernance (Terminé)
- [x] Rapatriement des cahiers des charges et rapports d'architecture.
- [x] Banc d'essai éliminatoire Blitz (`fontconfig-dlopen`, zéro GTK/Qt, X11, saisie FR, bascule CSS).
- [x] Rédaction de `ARCHITECTURE.md` et `ROADMAP.md`.
- [x] Initialisation du dépôt Git (`benthibaud/odv`).
- [x] Initialisation du workspace Cargo (`odv-core` + `odv-ui`).
- [x] Mise en place i18n dès la ligne 1 (pivot anglais + `locales/fr.po`).

## Phase 1 — Noyau AST & Format `.odv` (`odv-core`)
- [x] Définition de l'AST sémantique (`h1`–`h5`, `p`, `blockquote`, `ul`/`ol`, `aside`, classes `.only-print`/`.only-web`/`.only-epub`/`.only-slide`, `PageBreak`).
- [x] Sérialisation / désérialisation du conteneur ZIP `.odv` (`meta.json` avec `schema_version`, `document.json`, `styles/*.css`, `medias/`).
- [x] Gestion des mutations AST (déplacement de branches Carte Mentale) et historique Annuler/Rétablir (*Undo/Redo* par snapshots `Arc<DocumentAst>` avec partage structurel par nœud `Arc<BlockNode>` et regroupement de frappes `EditGroup::Coalesce`).
- [x] Tests de contrat sur `odv-core` (round-trip `.odv`, purge RGPD `.only-print`, séparation Présentation / Notes présentateur, déplacement de branche).

## Phase 2 — Éditeur Sémantique & Shell UI (`odv-ui`)
- [x] Fenêtre `winit` + `blitz-shell` + `anyrender_vello_cpu` (`fontconfig-dlopen`, `FontContext` partagé ; `sync_dom` incrémental à 3 niveaux : patch ciblé sur `#odv-{id}`, remplacement `#odv-main`, virtualisation par fenêtre de pages).
- [x] Correctif presse-papiers X11 (`arboard::Clipboard` persistant pour `Ctrl+C` / `Ctrl+V`).
- [x] Pont d'édition clavier/souris vers `odv-core` (saisie FR, sélection intra-bloc `Shift+←`/`→`, `Ctrl+←`/`→`, `Home`/`End`, `Ctrl+A`, `Delete`, `Ctrl+B`/`I`, niveaux `Ctrl+0..5`).
- [x] Micro-typographie automatique (`« »`, espaces insécables, `—`, `oe` $\rightarrow$ `œ`, profils régionaux `fr-FR` / `fr-CH` / `en`) et AutoTextes (`F3` / `/`, `autotext.json`).
- [x] Correcteur orthographique `spellbook` (100 % Rust / Nuspell) sur dictionnaires système Hunspell (`fr_FR`, `en_US`, zéro dépendance C).
- [x] Sélection souris exacte au caractère près, glisser-déposer et double-clic mot via `inline_layout_data` (Parley dans `blitz-dom`).
- [x] Autoscroll continu en bord de fenêtre lors d'une sélection souris par glisser-déposer (`odv-ui`).
- [x] Bascule en direct des feuilles CSS (`tokens.css` + CSS de vue via `F2`).

## Phase 2.5 — Assainissement Critique & Robustesse (Clôturé)
> **Statut :** Tous les points d'assainissement et d'autonomie UI sur blocs riches sont implémentés et vérifiés.  
> **Documentation de cadrage :** Consulter [NOTES_CADRAGE.md](file:///media/ben/Amovible/Antigravity/profile/antigravity/scratch/odv/NOTES_CADRAGE.md) et [ARCHITECTURE.md](file:///media/ben/Amovible/Antigravity/profile/antigravity/scratch/odv/ARCHITECTURE.md).
- [x] **Persistance & Sécurité UI :** Sauvegarde `Ctrl+S` (`.odv`) et confirmation/garde-fou sur `Échap` (zéro perte de données en cours de frappe).
- [x] **Suppression de l'état parallèle `select_all_document` :** Unification de `Ctrl+A` avec les sélections ordinaires (ancre au début, curseur à la fin) pour un comportement homogène sur toutes les commandes d'édition.
- [x] **Protection RGPD lors des fusions de blocs :** Cloisonnement strict des visibilités (`OnlyPrint` ne doit jamais devenir `All` lors d'un effacement multi-blocs).
- [x] **Affichage & Édition des Blocs Orphelins :** Prise en charge de `List` et `ThematicBreak` en vue Document interactive.
- [x] **Autonomie UI & édition des blocs riches :** création et édition via commandes `odv-core`, barre d'outils et inspecteur pour `Media` (import `.png`/`.jpg`/`.avif` via `attach_media_bytes`, `OdvMediaNetProvider` dans Blitz, URL papier QR code), `Table`, `StructuredList` et `Calc`.
- [x] **Unification Métrique Écran / PDF :** Moteur `layout_block` partagé et table de chasses AFM standard pour Helvetica / Liberation Sans (hauteurs de lignes, césures et sauts de page rigoureusement synchronisés).
- [x] **Découpage au collage :** Découpage systématique des `\n` collés en vrais paragraphes sémantiques.
- [x] **UI Shell Blitz :** Stabilisation de la barre d'outils (`position: fixed`, abandon de `sticky`/`blur` non supportés).

## Phase 3 — Les 4 Vues Caméléon
- [x] **Vue Écran / Présentation :** découpage en écrans (16:9 & portrait), notes présentateur, export HTML autonome (< 30 Ko) et export PDF plein écran (`16:9` & `Mobile`) avec purge RGPD (édition directe en vue Présentation limitée : rendu par diapositive via `render_slide_stage_html`).
- [x] **Vue Carte Mentale :** édition directe de l'arbre `h1`–`h5` (`Tab`, `Entrée`, `Ctrl+↑`/`↓`, `F4` replier/déplier), notes courtes non imprimées, import `.xmind` (XMind 8) et `.mm` (Freeplane/Docear/VYM).
- [x] **Vue Document Paginé :** gabarits A4/Letter, enveloppe fenêtre DL, coupures de page, export PDF imprimable.
- [x] **Export Livre Numérique (ePub 3) :** génération ePub 3 valide (`craft-epub`) exposée dans `odv-ui`.
- [x] **Vue Livre Numérique navigable dans `odv-ui` :** `ViewMode::Epub` exposé dans le sélecteur de vues et dans `F2` (mode lecture seule).

## Phase 4 — Interopérabilité Bureautique & Médias
- [x] Export `.odt` exposé dans `odv-ui` : moteur `odv-core` (`export_odt_bytes_with_medias`, traduction `styles/*.css` $\rightarrow$ `styles.xml`, capsule `source-meta.json`) relié à la barre d'outils et aux dialogues.
- [x] Réimport `.odt` (*round-trip* avec nettoyage des styles locaux bricolés).
- [x] Sas d'import `.docx` unidirectionnel (décontamination).
- [x] Médias AVIF / AVIF animés avec fallback PNG cliquable et QR-code sur papier.

## Phase 5 — Feuilles de Calcul Intégrées (`calc_model`), Listes Typées & Sas `.xlsx`/`.ods` (v1.0)
- [x] Modèle dimensionnel nommé (style Lotus Improv).
- [x] Évaluateur de formules lisibles avec graphe de dépendances DAG et stockage creux (`gridcraft` L0/L1).
- [x] Rendu tabulaire sémantique dans les 4 vues.
- [x] **Listes structurées typées (`model/lists.rs`, inspiration Grist, zéro SQLite) :** colonnes typées en JSON dans `document.json`, filtres/tris/regroupements côté projection, rendu tableau (A4 / 16:9) et fiches lisibles (ePub 3 / Portrait 9:16), agrégats `LIST_SUM`/`LIST_AVG`/`LIST_MIN`/`LIST_MAX`/`LIST_COUNT` utilisables dans `calc_model` et en ligne.
- [x] **Sas d'import multi-tableaux `.xlsx` / `.ods` (`craft-ods` + `gridcraft-xlsx`) :** détection des tables nommées + îlots contigus, sélection utilisateur, 3 destinations (`Table`, `StructuredList`, promotion assistée `CalcModel`), Undo atomique via `Command::InsertBlocks`.
- [x] **Stabilisation v1.0 :** *hostile-input sweep* étendu aux parseurs `.xlsx`/`.ods` (bombes `number-rows-repeated`, ZIP/XML invalides) ; mesure `sync_dom` sur 55 pages A4 (`scroll-only tick` isolé à `0.0002 ms/tic` ; reconstruction DOM complète `full sync_dom` mesurée à `5368.69 ms` en profil `dev` dont `4839.24 ms` dans `doc.resolve(0.0)`).
- [x] **Optimisation `sync_dom` sur documents longs :** mise à jour incrémentale à 3 niveaux (`apply_targeted_block_sync` sur `#odv-{id}`, remplacement `#odv-main`, virtualisation par fenêtre de pages `compute_page_window`).

### Note de cadrage — Modèle & Sources (13 déc. 2026)
- **Inspiration UX & modèle :**
  - **Decipad** *(open-source MIT)* : cohabitation prose + blocs de calcul nommés, *broadcasting* sur dimensions partagées, unités et insertion inline (`{Marge.Total}`) au fil du texte.
  - **Causal / Pigment** : formules globales par variables nommées et pivotage fluide sur la **projection** sans muter le modèle sous-jacent.
  - **Quantrix / Lotus Improv** : séparation stricte Dimensions / Items / Formules / Vues.
- **Socle Rust :** réutiliser les couches **L0/L1 de `storytold/gridcraft`** (`numfmt`, `math`, `functions` — 500+ fonctions, `MIT OR Apache-2.0`) + un **DAG sparse** sur mesure dans `odv-core` (sans importer le moteur de grille `A1:B14` en bloc).
- **Stratégie d'import `.xlsx` / `.ods` (Option C hybride — sas multi-tableaux type assistant CSV, via `craft-ods` et `gridcraft/crates/xlsx`) :**
  - **Détection multi-tableaux par feuille :** repérer les tables structurées nommées (`<tablePart>` `.xlsx`, plages `.ods`) et les îlots contigus (séparés par lignes/colonnes vides) afin que l'utilisateur coche le ou les tableaux à importer.
  - **3 destinations explicites par tableau sélectionné :**
    1. **Tableau sémantique simple :** valeurs calculées figées, sans moteur Excel.
    2. **Liste structurée typée (mini-base frugale) :** enregistrements + colonnes typées en JSON dans `document.json`, filtres/tris/regroupements côté projection, rendu tableau (A4) ou fiches (portrait/ePub), utilisable comme source d'agrégats pour `calc_model` (sans SQLite ni SGBD lourd).
    3. **Bloc `calc_model` (Lotus Improv) :** promotion assistée lorsque le tableau est régulier, avec confirmation par l'utilisateur des dimensions nommées et des formules globales.
