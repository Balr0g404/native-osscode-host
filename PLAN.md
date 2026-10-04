# Plan consolidé — IDE natif + runtime d’extensions VS Code

## 1. Objectif

Construire deux projets distincts.

### A. `native-vscode-host`

Runtime/bridge indépendant permettant à un éditeur natif d’exécuter et/ou d’interpréter des extensions VS Code sans dépendre d’Electron, Tauri ou de VS Code comme interface graphique.

```text
VS Code extension
        │
        ▼
Manifest + Compatibility Analyzer
        │
   ┌────┼───────────────┐
   ▼    ▼               ▼
Native  Node/Deno/Edge  Hybrid
loader  runtime         handling
        │
        ▼
native-vscode-host
        │
        ▼
EditorHost API
        │
   ┌────┴────┐
   ▼         ▼
  Zed      autre IDE
```

### B. IDE natif

Premier client complet de `native-vscode-host`, initialement basé sur un fork de Zed :

* Rust ;
* GPUI ;
* rendu GPU ;
* faible consommation RAM ;
* excellente réactivité ;
* compatibilité extensions VS Code ;
* Linux, Windows et macOS ;
* pas d’Electron ;
* pas de Tauri ;
* pas de WebView comme fondation de l’UI.

---

# 2. Plateformes cibles

Support dès le départ :

```text
Linux
Windows
macOS
```

Linux est la plateforme principale de développement initiale, mais aucun choix architectural ne doit empêcher Windows ou macOS.

Abstraire :

```text
IPC
process spawning
process lifecycle
paths
temporary directories
user directories
environment
signals
permissions
executable discovery
```

Ne jamais supposer :

* Bash ;
* `/home/...` ;
* `/tmp` ;
* séparateur `/` ;
* x86_64 uniquement.

---

# 3. Principe fondamental de performance

Le runtime d’extensions ne doit jamais être sur le chemin critique :

```text
Clavier
  ↓
Buffer Rust
  ↓
GPUI
  ↓
GPU
  ↓
Écran

       └── async → Extensions
```

Une extension lente ou bloquée ne doit pas ralentir :

* frappe ;
* scrolling ;
* navigation ;
* rendu ;
* buffers.

---

# 4. Architecture générale

```text
┌───────────────────────────────┐
│        IDE Rust / Zed         │
│ buffers / Git / LSP / DAP    │
│ terminal / workspace / UI     │
└──────────────┬────────────────┘
               │
         EditorHost API
               │
┌──────────────▼───────────────────────┐
│          native-vscode-host          │
│                                      │
│ Manifest Analyzer                    │
│ Compatibility Analyzer               │
│ Declarative Extension Loader         │
│ VSIX                                 │
│ protocol / types / lifecycle         │
│ capabilities / runtime manager       │
│ platform abstraction                 │
└──────────────┬───────────────────────┘
               │
      ExtensionRuntime
               │
      ┌────────┼────────┐
      ▼        ▼        ▼
    Node      Deno    Edge.js
```

---

# 5. Types d’extensions

Toute extension est classée avant activation.

## Déclarative

Aucun runtime JS requis.

Exemples :

```text
Color Themes
File Icon Themes
Product Icon Themes
TextMate grammars
Snippets
Language declarations
certaines configurations
```

Pipeline :

```text
VSIX
 ↓
Manifest
 ↓
Native loader
 ↓
IDE
```

Avantages :

* aucune RAM runtime ;
* aucune activation JS ;
* forte compatibilité ;
* excellente performance.

## Exécutable

Nécessite :

```text
main / browser
```

et donc :

```text
Node
Deno
ou Edge.js
```

## Hybride

Combine contributions déclaratives et code exécutable.

Les parties déclaratives doivent rester natives autant que possible.

---

# 6. Rôle des runtimes

## Node

Runtime de référence :

* compatibilité maximale ;
* comportement proche de VS Code ;
* oracle de débogage ;
* fallback permanent ;
* possibilité de réutiliser des composants de Code-OSS.

## Deno

Premier runtime alternatif :

* V8 ;
* bonne compatibilité Node ;
* CommonJS / ESM / npm ;
* Node-API ;
* permissions natives ;
* bonnes performances ;
* sandboxing.

Peut devenir le runtime préféré si les tests le justifient.

## Edge.js

Runtime expérimental :

* compatibilité Node comme objectif ;
* sandbox WASM/WASIX ;
* isolation forte ;
* faible overhead potentiel.

Intégration seulement si maturité et compatibilité multiplateforme suffisantes.

## Bun

Non prévu.

---

# 7. Compatibilité des runtimes par OS

Chaque runtime implémente :

```rust
trait ExtensionRuntime
```

et déclare ses capacités.

Matrice CI :

```text
             Linux   Windows   macOS

Node           ✓        ✓        ✓
Deno           ✓        ✓        ✓
Edge.js        ?        ?        ?
```

Une plateforme n’est déclarée supportée qu’après tests automatisés.

---

# 8. Séparation des projets et licences

## `native-vscode-host`

Licence :

```text
MIT OR Apache-2.0
```

Indépendant de Zed et réutilisable par d’autres éditeurs.

## `native-vscode-zed`

Adapter séparé :

```text
GPL-3.0-or-later
```

Mapping :

```text
EditorHost API
      ↕
Zed internals
```

## IDE basé sur Zed

```text
GPL-3.0-or-later
```

avec :

* nouveau nom ;
* nouveau logo ;
* nouvelle identité ;
* respect des licences et marques de Zed.

## GPUI

Apache-2.0.

Possibilité à long terme de remplacer le fork Zed par un editor core propre.

---

# 9. Licences des briques

```text
Code-OSS       MIT
Node           MIT + licences tierces
Deno           MIT
Edge.js        MIT
GPUI           Apache-2.0
```

Prévoir :

```text
licenses/
├── node/
├── deno/
├── edgejs/
├── code-oss/
└── third-party/
```

CI :

```text
cargo-deny
cargo-about
```

---

# 10. Marketplace et extensions

Abstraction :

```text
ExtensionRegistry
├── Open VSX
├── VSIX local
├── registry privé
└── endpoint configurable
```

Open VSX par défaut.

Microsoft Marketplace non requis.

Toujours distinguer :

```text
compatibilité technique
≠
autorisation juridique
```

Chaque extension conserve sa propre licence.

---

# 11. Structure de `native-vscode-host`

```text
native-vscode-host/
├── crates/
│   ├── native-vscode-core
│   ├── native-vscode-protocol
│   ├── native-vscode-types
│   ├── native-vscode-runtime
│   ├── native-vscode-platform
│   ├── native-vscode-vsix
│   ├── native-vscode-gallery
│   ├── native-vscode-api
│   ├── native-vscode-compat
│   ├── native-vscode-theme
│   └── native-vscode-testkit
│
├── runtimes/
│   ├── node
│   ├── deno
│   └── edge
│
├── fixtures/
├── tests/
└── benchmarks/
```

Création progressive uniquement.

---

# 12. `native-vscode-compat`

Sous-système central chargé d’analyser une extension avant exécution.

Sources :

## A. Manifest

Analyser :

```text
engines.vscode
main
browser
activationEvents
contributes.*
extensionDependencies
extensionPack
extensionKind
capabilities
```

## B. Analyse statique du JS

Détecter notamment :

```text
vscode.commands.*
vscode.workspace.*
vscode.window.*
vscode.languages.*
vscode.debug.*
Node APIs
worker_threads
child_process
native modules
WebViews
```

Prévoir un parseur JS/TS type Oxc ou SWC.

## C. Observation runtime

Lors des tests ou de l’exécution :

```text
API réellement appelées
runtime utilisé
erreurs
unsupported calls
plateforme
```

---

# 13. Modèle de compatibilité

Ne pas présenter un pourcentage comme une probabilité de fonctionnement.

Afficher séparément :

```text
API coverage
Runtime compatibility
Platform compatibility
UI compatibility
Blocking capabilities
Analysis confidence
Observed compatibility
```

Exemple :

```text
Prettier

API coverage       96 %
Node               Supported
Deno               Likely supported
Linux              Tested
Windows            Tested
macOS              Tested

Status:
LIKELY COMPATIBLE

Confidence:
HIGH
```

États :

```text
Compatible
Likely compatible
Partial
Unsupported
Unknown
```

---

# 14. Blockers

Certaines fonctionnalités peuvent être bloquantes même avec une couverture élevée.

Exemple :

```text
API coverage: 94 %

Required:
vscode.window.createWebviewPanel

WebView support:
unsupported

Status:
PARTIAL / BLOCKED
```

Le moteur doit donc privilégier les dépendances critiques plutôt qu’un score global naïf.

---

# 15. Base de compatibilité

Maintenir progressivement une base versionnée :

```text
publisher.extension
version
├── APIs utilisées
├── Node
├── Deno
├── Edge
├── Linux
├── Windows
├── macOS
├── IDE version
├── résultat tests
└── date de validation
```

Cette base pourra être distribuée séparément du runtime.

---

# 16. `native-vscode-theme`

Gestion native des extensions d’apparence officielles.

## Color Themes

Support :

```text
workbench colors
TextMate tokenColors
semanticTokenColors
```

Mapping :

```text
VS Code Theme Color
        ↓
EditorTheme abstraction
        ↓
Zed / autre IDE
```

La compatibilité peut être calculée précisément :

```text
312 / 326 color IDs mapped
95.7 % coverage
```

Les couleurs correspondant à des surfaces inexistantes chez notre IDE peuvent simplement rester non mappées.

## File Icon Themes

Support :

```text
file names
file extensions
folder names
languages
expanded folders
light/dark variants
SVG
font glyphs
```

## Product Icon Themes

Mapping :

```text
VS Code product icon ID
        ↓
NativeProductIcon
        ↓
IDE UI
```

La couverture dépendra des fonctionnalités réellement présentes dans l’IDE.

---

# 17. Extensions modifiant directement le workbench

Les extensions basées sur :

```text
Custom CSS
DOM injection
Electron workbench internals
patching VS Code files
```

seront :

```text
UNSUPPORTED
```

Le projet ne doit jamais reproduire le DOM ou l’architecture Chromium de VS Code.

---

# 18. Declarative Extension Loader

Le bridge doit pouvoir charger nativement sans runtime :

```text
themes
icon themes
grammars
snippets
language definitions
certaines configurations
```

Exemple :

```text
Theme VSIX
 ↓
VSIX parser
 ↓
Compatibility Analyzer
 ↓
Declarative Loader
 ↓
Theme Translator
 ↓
GPUI
```

Runtime :

```text
0 MB
```

---

# 19. `native-vscode-platform`

Abstraire :

```text
IPC
process spawning
termination
paths
temp dirs
user dirs
environment
signals
permissions
executable discovery
```

Le reste du projet doit ignorer autant que possible l’OS utilisé.

---

# 20. `EditorHost`

API générique :

```rust
pub trait EditorHost {
    fn commands(&self) -> &dyn CommandHost;
    fn workspace(&self) -> &dyn WorkspaceHost;
    fn documents(&self) -> &dyn DocumentHost;
    fn window(&self) -> &dyn WindowHost;
    fn languages(&self) -> &dyn LanguageHost;
}
```

Aucun type Zed ou spécifique OS.

`EditorHost` est le binding Rust de cette API. L’API de référence est indépendante du langage de l’éditeur : voir M23.

---

# 21. Protocole

Premier POC :

```text
stdin/stdout
+
JSON Lines
```

Puis éventuellement :

```text
Linux/macOS → Unix socket
Windows     → Named Pipe
```

derrière :

```rust
trait Transport
```

Optimisations possibles plus tard :

* MessagePack ;
* CBOR ;
* Protobuf ;
* binaire custom ;
* shared memory.

Uniquement après benchmarks.

---

# 22. Gestion mémoire

Objectifs indicatifs :

```text
Core IDE cold start      < 150–200 MB
Idle workspace           < 250 MB
Extension host idle      < 100 MB idéalement
IDE + extensions légères < 400 MB cible
```

Mesures séparées sur les trois OS.

Profiler :

```text
Editor Core
Extension Runtime
Extensions
Language Servers
Terminal
Other processes
```

Les extensions déclaratives doivent idéalement ajouter un coût runtime quasi nul.

---

# 23. Lazy loading

Au démarrage :

```text
IDE
├── Rust core
└── JS runtime : absent
```

Les manifests sont lus sans exécuter de JS.

Le runtime démarre uniquement lorsqu’un `activationEvent` ou une partie exécutable le nécessite.

---

# 24. Lifecycle

À terme :

* activation à la demande ;
* arrêt après inactivité ;
* redémarrage après crash ;
* isolation de groupes d’extensions ;
* mesure RAM/CPU ;
* limites ressources.

---

# 25. Sécurité

## Deno

Permissions :

```text
filesystem
network
environment
process execution
FFI
```

## Edge.js

Isolation potentielle :

```text
WASM/WASIX
```

Politique homogène sur les trois OS autant que possible.

---

# 26. WebViews

L’IDE n’utilise jamais une WebView comme fondation.

Les extensions nécessitant officiellement une WebView pourront plus tard utiliser :

```text
extension
   ↓
isolated WebView
   ↓
native panel
```

Support tardif et optionnel.

---

# 27. Compatibilité API

Capacités principales :

```text
Commands
Workspace
Documents
Languages
Diagnostics
Terminal
Debug
SCM
Themes
Icons
Grammars
Snippets
WebView
Notebook
Authentication
```

Chaque capability est :

```text
supported
partial
unsupported
```

---

# 28. Corpus de tests

Progressivement :

```text
Hello World
Color Theme
File Icon Theme
Product Icon Theme
Grammar
Snippets
Prettier
ESLint
YAML
Python
GitLens
```

Matrice :

```text
              Linux             Windows           macOS
              Node Deno Edge    Node Deno Edge    Node Deno Edge

Hello World    ✓    ✓    ?      ✓    ✓    ?      ✓    ✓    ?
Prettier       ✓    ?    ?      ?    ?    ?      ?    ?    ?
```

Les extensions déclaratives sont testées sans runtime.

---

# 29. Roadmap

## M0 — POC Node / Linux

```text
VS Code Hello World
        ↓
Node
        ↓
fake vscode API
        ↓
JSON Lines
        ↓
Rust TestEditor
```

Support :

```text
commands.registerCommand
window.showInformationMessage
```

---

## M1 — Industrialisation + multiplateforme

Ajouter :

* tests automatisés ;
* logs ;
* erreurs ;
* lifecycle ;
* CI ;
* fmt ;
* clippy ;
* licence checks.

Puis valider le même POC sur :

```text
Linux
Windows
macOS
```

---

## M2 — Abstractions cœur

Créer :

```text
Platform
Transport
ExtensionRuntime
RuntimeCapabilities
EditorHost
```

---

## M3 — Deno

Même Hello World sous Deno sur :

```text
Linux
Windows
macOS
```

---

## M4 — Benchmarks Node / Deno

Comparer :

* startup ;
* RAM ;
* CommonJS ;
* ESM ;
* npm ;
* child_process ;
* workers ;
* Node-API ;
* module hooks.

---

## M5 — RPC réel

Ajouter :

```text
request IDs
responses
notifications
timeouts
errors
cancellation
```

---

## M6 — Manifest

Support :

```text
package.json
main
browser
activationEvents
contributes
engines.vscode
extensionDependencies
extensionKind
```

---

## M7 — VSIX

```text
VSIX
 ↓
parse
 ↓
validate
 ↓
extract
 ↓
install
 ↓
classify
```

---

## M8 — Compatibility Analyzer

Créer `native-vscode-compat`.

Support :

```text
manifest analysis
static JS analysis
API coverage
runtime requirements
platform requirements
blockers
confidence
compatibility report
```

---

## M9 — Extensions déclaratives

Créer les loaders natifs pour :

```text
Color Themes
File Icon Themes
Product Icon Themes
Grammars
Snippets
Language declarations
```

Créer `native-vscode-theme`.

Premier résultat visible :

> installer un thème VS Code dans l’IDE sans lancer Node ni Deno.

---

## M10 — Workspace / Documents

Support :

```text
vscode.workspace
Uri
Position
Range
TextDocument
TextEditor
WorkspaceEdit
```

Événements :

```text
open
change
save
close
```

Attention :

```text
Windows drive letters
UNC paths
case sensitivity
symlinks
Unicode
```

---

## M11 — Languages / Diagnostics

Ajouter :

```text
Diagnostic
DiagnosticCollection
Completion
Hover
Definition
Formatting
```

---

## M12 — Première extension réelle

Cible :

```text
Prettier
```

Pipeline :

```text
VSIX
 ↓
Compatibility Analyzer
 ↓
runtime selection
 ↓
native-vscode-host
 ↓
TestEditor
 ↓
document formatted
```

Puis :

```text
ESLint
YAML
```

Validation sur les trois OS.

---

## M13 — Code-OSS Extension Host

Étudier/réutiliser les composants MIT pertinents.

Objectifs :

* meilleure fidélité ;
* meilleure compatibilité ;
* éviter du code maison inutile.

---

## M14 — Évaluation Edge.js

Tester :

* Linux ;
* Windows ;
* macOS ;
* compatibilité Node ;
* RAM ;
* startup ;
* sandbox WASIX.

Intégration seulement si avantage réel.

---

## M15 — Adapter Zed

Créer :

```text
native-vscode-zed
GPL-3.0-or-later
```

Mappings :

```text
WindowHost    → Zed UI
DocumentHost  → Zed Buffer
CommandHost   → Zed Actions
WorkspaceHost → Zed Workspace
ThemeHost     → Zed / GPUI theme system
```

---

## M16 — Hello World dans l’IDE

```text
Command Palette
      ↓
VS Code extension
      ↓
runtime
      ↓
native-vscode-host
      ↓
adapter Zed
      ↓
notification GPUI
```

Validation Linux / Windows / macOS.

---

## M17 — Thèmes et apparence dans l’IDE

Valider réellement :

```text
Color Themes
File Icon Themes
Product Icon Themes
Grammars
Snippets
```

Afficher le taux de mapping dans l’Extension Manager.

---

## M18 — Extension Manager

Afficher :

```text
Installed
Enabled
Disabled
Extension type
Runtime
Permissions
API coverage
Compatibility status
Confidence
Blocking capabilities
Memory
Tested platforms
```

Exemple :

```text
Catppuccin

Type:
Declarative Theme

Runtime:
None

Workbench colors:
94 %

Syntax tokens:
100 %

Status:
Compatible
```

---

## M19 — Registry

Ajouter :

```text
Open VSX
local VSIX
private registry
custom endpoint
```

---

## M20 — Compatibility Database

Persistante et partageable :

```text
extension
version
runtime
platform
API coverage
observed calls
known blockers
test results
IDE version
```

---

## M21 — Permissions / sandbox

Deno :

```text
filesystem
network
process
environment
FFI
```

Edge :

```text
WASM/WASIX
```

---

## M22 — Runtime selection

Politique possible :

```text
Declarative → Native loader
Node        → maximum compatibility
Deno        → preferred secure runtime
Edge.js     → sandboxed Node alternative
```

Le choix final dépend des benchmarks et de la base de compatibilité.

---

## M23 — Intégration dans d’autres IDE

Objectif : vérifier que `native-vscode-host` est réellement réutilisable par des éditeurs construits sur des technologies différentes, sans modifier le cœur ni l’API `EditorHost`.

Candidats initiaux (technologies d’extension à confirmer au début du jalon) :

```text
IDE             Extensions de l’éditeur         Adapter probable
Sublime Text    plugins Python                  package Python + daemon
Geany           plugins C (GTK, Scintilla)      plugin C
Kate            plugins C++ (KTextEditor, Qt)   plugin C++
```

À envisager ensuite : Lapce (Rust), Neovim (Lua / RPC), Helix, Emacs.

### Principe

`native-vscode-host` est un pont : il expose une API que n’importe quel IDE peut utiliser, quelle que soit sa technologie (§1, §42 : « éditeur-agnostique »). L’API de référence est donc indépendante du langage : c’est un protocole. Le trait Rust `EditorHost` (§20) n’en est que le binding natif, en processus, pour un IDE écrit en Rust.

Ce qui existe aujourd’hui : le protocole de §21 relie le host aux runtimes d’extensions. Il manque son pendant côté éditeur, c’est-à-dire ce qu’un IDE reçoit (notifications, demandes d’invite, applyEdit) et ce qu’il envoie (documents, dossiers, événements, demandes de providers). Ce sont aujourd’hui les méthodes et notifications de `ExtensionHost` / `EditorHost` ; M23 les expose en un contrat neutre.

Travail à faire :

* spécifier ce protocole éditeur ↔ host (messages, versions, erreurs), à partir de ce que `EditorHost` et `ExtensionHost` font déjà ;
* le servir par un transport (socket / Named Pipe, §21) depuis un processus `native-vscode-host` ;
* garder `EditorHost` comme binding Rust, une implémentation parmi d’autres du même contrat ;
* évaluer, seulement si un IDE l’exige, une bibliothèque C (cdylib) pour l’embarquer dans son processus.

Critères d’évaluation : mémoire ajoutée (important pour des éditeurs légers comme Geany), latence, simplicité de l’adapter, isolation d’un crash du runtime, stabilité et versionnage du contrat.

### Étapes par IDE

* Hello World : une commande d’extension VS Code déclenche une notification dans l’IDE ;
* documents, diagnostics, formatage (M10–M11) ;
* thèmes et grammaires déclaratifs, convertis vers le format propre à l’IDE si cela a un sens ;
* matrice de couverture `EditorHost` × IDE : ce qui est supporté, partiel, impossible.

### Licences

Chaque adapter est un projet séparé. Sa licence doit être compatible avec celle de l’éditeur visé ; le cœur reste `MIT OR Apache-2.0` (§8). Un adapter pour un éditeur propriétaire n’impose aucune licence au cœur.

### Hors périmètre

* parité fonctionnelle complète avec VS Code ;
* dépendance du cœur à un IDE particulier.

Validation sur les plateformes où l’IDE existe, avec la CI correspondante (§7).

---

# 30. Distribution multiplateforme

Prévoir :

```text
Linux
├── deb
├── rpm
├── AppImage éventuel
└── tar

Windows
├── MSI/MSIX
└── portable archive

macOS
├── dmg
└── app bundle
```

Les runtimes nécessaires doivent pouvoir être embarqués avec l’application.

---

# 31. Architectures CPU

Cibles :

```text
Linux x86_64
Linux ARM64

Windows x86_64
Windows ARM64 à terme

macOS Apple Silicon
macOS x86_64 si pertinent
```

---

# 32. CI multiplateforme

Dès M1 :

```text
Linux
Windows
macOS
```

Pipeline minimal :

```text
cargo fmt --check
cargo check
cargo clippy
cargo test
license check
Node POC
```

Puis :

```text
Deno
Edge
VSIX fixtures
compat analyzer
theme tests
integration tests
memory benchmarks
packaging tests
```

---

# 33. Benchmarks

Par OS :

```text
startup
idle RSS
active RSS
extension activation
runtime startup
IPC latency
workspace loading
large files
runtime shutdown
theme loading
compat analysis time
```

Comparer les régressions sur une même plateforme.

---

# 34. Filesystem

Tester :

```text
/home/user/project
/Users/user/project
C:\Users\User\project
\\server\share\project
```

Gérer :

* séparateurs ;
* volumes ;
* UNC ;
* symlinks ;
* casse ;
* Unicode ;
* chemins longs ;
* permissions.

---

# 35. Processus

Les extensions peuvent lancer :

```text
git
node
python
php
docker
npm
...
```

Abstraire :

```text
PATH
PATHEXT
.exe/.cmd/.bat
quoting
environment inheritance
process groups
signals
termination
```

---

# 36. Shell / terminal

Support potentiel :

```text
Linux: bash/zsh/fish
macOS: zsh/bash
Windows: PowerShell/cmd/Git Bash/WSL
```

Ne jamais imposer un shell.

---

# 37. Remote development

Pas MVP, mais architecture compatible à terme avec :

```text
SSH
containers
WSL
remote Linux
```

Le protocole ne doit pas supposer que le runtime est local.

---

# 38. Politique d’optimisation

Pas d’optimisation sans mesure.

Priorités :

1. UI native ;
2. core Rust ;
3. extensions hors chemin critique ;
4. declarative extensions natives ;
5. lazy loading ;
6. lifecycle ;
7. batching ;
8. IPC ;
9. runtime JS ;
10. shared memory si nécessaire.

---

# 39. Ordre concret de travail

```text
1. Repository native-vscode-host
2. Rust workspace
3. JSON Lines protocol
4. TestEditor
5. Node mini-host
6. Hello World Linux
7. Tests automatisés
8. CI Windows + macOS
9. Hello World Node sur 3 OS
10. Platform / Transport / Runtime abstractions
11. Deno sur 3 OS
12. Node/Deno benchmarks
13. RPC réel
14. Manifest
15. VSIX
16. Compatibility Analyzer
17. Native declarative loaders
18. Themes / icons / grammars / snippets
19. Workspace/Documents
20. Languages/Diagnostics
21. Prettier
22. ESLint / YAML
23. Code-OSS Extension Host
24. Edge.js evaluation
25. Zed adapter
26. Hello World dans Zed
27. Themes VS Code dans Zed
28. Extension Manager
29. Open VSX
30. Compatibility Database
31. permissions/sandbox
32. packaging
33. optimisation RAM/IPC
```

---

# 40. Ce qu’on ne fait pas au début

Pas encore de :

```text
Marketplace Microsoft
GitLens
Python
WebViews
Edge.js
binary protocol
shared memory
multi-host
remote development
DOM/CSS compatibility layer
optimisations prématurées
```

---

# 41. Définition des succès

## Premier succès

```text
VS Code extension
→ Node
→ Rust
→ Hello World
```

sans VS Code ni Electron.

## Premier succès multiplateforme

```text
Linux    ✓
Windows  ✓
macOS    ✓
```

## Premier succès déclaratif

```text
Theme VS Code
→ VSIX
→ Compatibility Analyzer
→ Native Theme Loader
→ IDE
```

sans runtime JS.

## Succès intermédiaire

```text
Prettier VSIX
→ Analyzer
→ Node/Deno
→ native-vscode-host
→ TestEditor
→ document formatted
```

## Succès du double projet

```text
IDE natif basé sur Zed
→ extensions VS Code déclaratives et exécutables
→ analyse automatique de compatibilité
→ runtime adapté
→ native-vscode-host
→ GPUI
```

avec :

* Linux / Windows / macOS ;
* faible RAM ;
* UI native ;
* aucun Electron/Tauri ;
* runtime hors chemin critique ;
* extensions déclaratives chargées nativement ;
* compatibilité calculée et observée ;
* Node fallback ;
* Deno sandboxé ;
* Edge.js optionnel ;
* Open VSX ;
* licences propres ;
* bridge réutilisable par plusieurs IDE ;
* validé dans au moins un IDE qui n’est pas basé sur Zed ni sur Rust (M23).

---

# 42. Vision long terme

Le composant stratégique est :

```text
native-vscode-host
```

Il doit devenir :

```text
éditeur-agnostique
OS-agnostique
runtime-agnostique
extension-aware
compatibility-aware
```

Architecture cible :

```text
                    native-vscode-host
                           │
         ┌─────────────────┼─────────────────┐
         │                 │                 │
         ▼                 ▼                 ▼
 Declarative native     Runtime JS      Compatibility
     loaders         Node/Deno/Edge        engine
         │                 │                 │
         └─────────────────┼─────────────────┘
                           │
                      EditorHost
                           │
             ┌─────────────┼─────────────┐
             ▼             ▼             ▼
            Zed          Lapce        autre IDE
```

Le fork Zed reste la première implémentation complète. À terme, il pourra être remplacé par un editor core propre basé sur GPUI sans remettre en cause le reste de l’écosystème.
