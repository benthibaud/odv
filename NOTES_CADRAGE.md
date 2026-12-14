# Notes de Cadrage — Projet `odv` (Open Document View)

> Document de passation pour démarrer une nouvelle session directement depuis le dossier `odv/`.  
> Références historiques antérieures (15 sept. 2026) rapatriées dans ce dossier : `./cahier_des_charges_traitement_de_texte_moderne.md` et `./rapport_gnumeric_architecture_performance.md` (origine : `/media/ben/Amovible/Antigravity/profile/antigravity/brain/d2796729-3bf6-4818-b89a-22d0ee33faaa/`).  
> Briques Rust externes inventoriées : `./SOURCES_POTENTIELLES_ARTCRAFT.md` (écosystème `storytold/craft-libs`, `wordcraft`, `gridcraft`, licence Apache-2.0).

---

## 1. Concept Central & Source Unique
- **Principe :** Un seul document source sémantique (`.odv`) projetable et éditable sous plusieurs formes, sans duplication de contenu ni mise en forme locale anarchique (*guard rails* : zéro `<div>`/`<span>` arbitraire, 1 à 3 polices max, échelle typographique modulaire).
- **4 vues caméléon sur la Source Unique :**
  1. **Carte Mentale (façon XMind) :** Manipulation exclusive de l'arbre des titres (`h1`–`h5`), réorganisation de branches ; les infos complémentaires courtes jouent le rôle de **commentaires non imprimés**.
  2. **Document Paginé / ODT :** Édition de type traitement de texte gouvernée par feuille de style, format **A4 / Letter**, gestion des coupures de page imprimables, en-têtes/pieds de page, enveloppe à fenêtre DL. Sert pour **`.odt`** et **PDF imprimable**.
  3. **Livre Numérique (ePub 3) :** Chapitres, flux adaptatif liseuse/smartphone, reprise de lecture.
  4. **Écran / Présentation :** HTML découpé en écrans (**Desktop 16:9** ou **Smartphone portrait**), avec transitions entre écrans et apparitions progressives optionnelles ; export **HTML autonome** et **PDF écran**.

## 2. Format du Fichier `.odv` (Acté)
- **Conteneur ZIP structuré (`mon_document.odv`) :**
  - `meta.json`
  - `document.json` : AST sémantique pur (nœuds typés avec métadonnées transversales : notes de carte mentale, marqueurs de saut de page papier / écran, ordre d'apparition, classes `.only-print` / `.only-web` / `.only-epub` avec purge physique des blocs privés à l'export web).
  - `styles/` : Feuilles de style stockées en **`.css` standards et directement extractibles/importables** (`tokens.css`, `document.css`, `epub.css`, `presentation.css`). Traduction vers `styles.xml` uniquement au moment de l'export `.odt`.
  - `medias/` : Images/animations **AVIF** (+ PNG statique cliquable dans PDF/ODT et lien/QR code sur papier).
- **Feuilles de calcul intégrées (modèle Lotus Improv) :**
  - Blocs `calc_model` fondés sur des **dimensions nommées** et des **formules lisibles par variables nommées** (ex. `Marge = Revenus - Charges`), plutôt que des coordonnées `B2:B14`.
- **Interopérabilité :**
  - Import `.docx` unidirectionnel (sas de décontamination).
  - *Round-Trip* `.odt` avec capsule `source-meta.json` et nettoyage des styles bricolés au retour de LibreOffice.
  - AutoTextes (`F3` / `/`, `autotext.json`) et micro-typographie automatique.

## 3. Contraintes Techniques & Architecture (Actées)
- **Langage cœur :** **Rust** (`odv-core`), strictement découplé de l'interface.
- **Zéro dépendance GTK, zéro dépendance Qt :** Doit fonctionner aussi bien sur **antiX** (X11 léger) que sur des environnements de bureau modernes (X11 et Wayland).
- **Pas de dépendance à un navigateur externe** pour faire tourner l'application (écarté pour les mêmes raisons que WebKitGTK).
- **Pas de backend provisoire jetable** (leçon du projet *TiMonde* : éviter d'adapter l'UI dans un second temps après que la structure a pris des biais).
- **Internationalisation (i18n) dès la ligne 1 (leçon *TiMonde*) :**
  - **Langue pivot du code source : Anglais strict** (zéro chaîne française en dur dans le code).
  - **Traduction active dès le départ : Français (`fr.po` / Gettext) uniquement** pour les tests, sans traduire 55 langues avant maturité.

## 4. Statut Courant & Priorité Immédiate pour la Prochaine Session

> [!IMPORTANT]
> **ALERTE PASSATION — AUDIT OPUS & PLAN RÉVISÉ (21 nov. 2026) :**
> Un audit critique approfondi a été mené sur le code existant et sur le plan d'assainissement.
> **À la réouverture du projet, consulter impérativement en priorité absolue :**
> 1. Le rapport d'audit exhaustif : `./AUDIT_OPUS_CRITIQUE.md` (copie pérenne dans le projet) et l'artifact d'audit associé.
> 2. Le plan d'implémentation révisé : `./implementation_plan.md`.
>
> **Rappels clés des faiblesses critiques relevées par l'audit Opus à traiter avant toute nouvelle phase :**
> - **Absence de persistance UI (Urgence 1) :** Pas de `Ctrl+S`, et `Échap` quitte l'application sans confirmation (perte de données immédiate).
> - **Ctrl+A & Modèle de sélection :** Ne pas poser de rustines sur `select_all_document`. Supprimer cet état parallèle et unifier `Ctrl+A` avec les sélections ordinaires (ancre au 1er bloc, curseur au dernier).
> - **Fuite RGPD lors des fusions de blocs :** Une sélection multi-blocs supprimée fusionne le contenu restant sans respecter les niveaux de visibilité (`OnlyPrint` ne doit jamais devenir `All`).
> - **Blocs orphelins :** Les listes (`List`) et filets (`ThematicBreak`) sont invisibles en vue Document mais paginés et imprimés en PDF, et risquent d'être supprimés à l'aveugle par l'utilisateur.
> - **Unification Écran / Pagination / PDF :** La césure heuristique n'est pas le vrai problème : ce sont les métriques (tailles, largeurs, interlignes) qui sont triplées. Il faut un `layout_block` unique avec table de chasses AFM standard.
> - **Limitations Blitz 0.3.0-beta.4 :** Pas de `position: sticky` (traité comme relative/static) ni de `backdrop-filter: blur`. Utiliser `position: fixed`.
> - **Micro-typographie au collage :** Ne pas altérer le texte collé par lot (ne pas corrompre URLs/code) mais découper les `\n` en vrais paragraphes distincts.

---

## 5. Environnement Vérifié
- **Machine :** Ubuntu 24.04 (`x86_64`, Linux `7.0.0-43-generic`), session active **`x11`** (`DISPLAY=:0.0`).
- **Rust :** `rustc 1.99.0` (2026-09-28), `cargo 1.99.0` (2026-08-27), `cc`, `pkg-config`, `vulkaninfo` présents (pas de `-dev` `fontconfig`/`freetype2`/`vulkan` dans `pkg-config`).
