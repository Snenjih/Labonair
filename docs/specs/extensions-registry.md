# Spec: Extension-Registry und Marketplace (GitHub-Repo, Index, Cache, Installation)

Teil 4 von 4 (Gesamtreihenfolge: README und Teil 1; ADR-Nummer 0029). Setzt [extensions-platform.md](extensions-platform.md) bis einschließlich EXT-4 voraus (Paketformat, Host, Tab mit Marketplace-Hülle). Für Sprach- und Server-Pakete zusätzlich [extensions-languages.md](extensions-languages.md) LNG-8 (Binär-Download bei Zustimmung); Code-Pakete aus der Registry brauchen [extensions-code.md](extensions-code.md) EXC-2 (Berechtigungen) — bis dahin werden Registry-Pakete der Art `code` vom Client **abgelehnt**. Entscheidungen, Invarianten und "Regeln für den ausführenden Agent" aus Teil 1 gelten unverändert.

## Steckbrief

| | |
|---|---|
| Status | Entwurf |
| Herkunft | Gespräch vom 2026-12-22 (Marketplace über GitHub-Repo, PR-Upload, Index, Cache, README), Zed-Vergleich (`zed-industries/extensions`: Einträge per PR, Review, Version-Bumps; Details nicht aus dem Repo geprüft) |
| Abhängigkeiten | Teil 1: EXT-0 bis EXT-4; Teil 3: LNG-8 (Server-Pakete); Teil 2: EXC-2 (Code-Pakete) |
| Berechtigungen | **Nach außen gerichtet:** neues GitHub-Repo, Releases, Secrets, CI. Der Agent legt nur lokale Dateien an (REG-1) und **fragt vor** jedem `gh repo create`, `git push`, Secret-Anlegen, Release. Netzzugriff der App nur nach Nutzeraktion. Ändert `docs/product.md` (Marketplace-Freigabe) und `docs/security.md` |
| Standardzustand | Die App kontaktiert die Registry nur, wenn der Nutzer den Marketplace öffnet oder aktualisiert. Update-Check im Hintergrund ist aus |

## Entscheidungen des Nutzers (verbindlich)

1. Der Marketplace ist ein **GitHub-Repo**; jeder kann per **Pull Request** eine eigene Extension eintragen.
2. Das Repo hat **Bereiche je Art** (Themes, Icon-Themes, Sprachen, Language Server, Keymaps, Snippets, Code).
3. Ein **Index** plus **lokaler Cache**: die App lädt den Index, durchsucht ihn lokal und holt Details (README) erst bei Auswahl; kein Durchsuchen tausender Einträge je Anfrage.
4. Extensions geben eine **README** an; sie wird in den Details gezeigt.
5. Installieren, Deinstallieren, Aktivieren, Deaktivieren, Aktualisieren aus dem Tab; Berechtigungen sehen vor der Installation (Teil 1 und 2).
6. Themes und alle anderen Arten laufen über dieselbe Registry.

Annahmen (im Protokoll bestätigen oder ändern): Repo-Name `Snenjih/labonair-extensions`; Extension-Code liegt in **eigenen Repos**, die Registry zeigt per Repo-URL, Pfad und Commit-SHA darauf (kein Code im Registry-Repo); Index und Artefakte liegen als GitHub-Release-Assets bzw. auf einem Index-Branch; der Index ist mit einem **eigenen** Minisign-Schlüssel signiert (nicht dem Updater-Schlüssel); Update-Check nur auf Nutzeranfrage oder, wenn `extensions.checkForUpdates` an ist.

## Regeln für den ausführenden Agent

Alle aus Teil 1, zusätzlich:
- **Nichts nach außen ohne Freigabe:** Kein `gh repo create`, kein `git push`, kein Anlegen von Secrets/Schlüsseln, kein Release, kein echter Netzzugriff gegen GitHub in Tests (nur lokale Test-HTTP-Server). Lokale Dateien für das Registry-Repo entstehen im Ordner `~/Developer/active/labonair-extensions/` (neues, eigenes Repo; `git init` lokal ist erlaubt, kein Remote). Der Ordner liegt **außerhalb** dieses Repos (Developer-Regel 1: ein Projekt = ein Repo; Repo-Gruppierung nach Developer-Regel 3 entscheidet der Nutzer, ggf. Verschieben später).
- **Öffentlicher Schlüssel:** `REGISTRY_PUBLIC_KEY: &str = ""` in `labonair-extensions` bleibt leer, bis der Nutzer den echten Schlüssel einträgt (Anleitung in `docs/release.md`, nicht durch den Agent). `RegistryClient::new(base_url, public_key)` bekommt beides injiziert; mit leerem Schlüssel zeigt der Marketplace "The Marketplace is not configured in this build." und macht keinen Netzzugriff. Tests erzeugen ein Schlüsselpaar zur Laufzeit. Für die manuelle Sichtprüfung (REG-5) gibt es **nur** in Debug-Builds (`cfg(debug_assertions)`) `LABONAIR_DEV_REGISTRY=<url>,<public-key-base64>`; ein Test belegt, dass diese Variable im Release-Profil nicht ausgewertet wird (`cfg!`-Prüfung der Funktion, die sie liest).
- `scripts/check.sh` darf kein Netz brauchen.

## Ziel

Nutzer finden, prüfen und installieren Extensions aus einem öffentlichen, per PR gepflegten Verzeichnis, ohne dass die App Tausende Einträge je Suche durchsucht oder bei jedem Start das Netz braucht. Der Weg vom PR zur installierbaren Version ist maschinell geprüft, signiert und nachvollziehbar.

**Grundsätze.**
- **Review ist die Sicherheitsgrenze.** Ein Registry-Eintrag verweist auf einen unveränderlichen Stand (Commit-SHA); die CI baut daraus das Artefakt, ermittelt den Berechtigungs-Diff und gibt Fehler aus. Menschen genehmigen den PR.
- Die App vertraut dem **signierten Index** und prüft jedes Artefakt gegen dessen **sha256**; nichts Unsigniertes wird installiert.
- Daten-Pakete sind Standard; Code-Pakete haben zusätzliche Hürden (CI-Berechtigungsliste im PR sichtbar, Label "high-risk").
- Offline bleibt alles Lokale nutzbar; der Marketplace zeigt den zuletzt gecachten Index mit Hinweis "offline".

**Nicht-Ziele.** Konten, Bewertungen, Download-Zähler, Bezahlung, Telemetrie, eigener Hosting-Server (alles auf GitHub), automatische Updates ohne Zustimmung, Installation aus beliebiger URL, Extension-Packs, Kommentare im Store.

## Ist-Stand (nichts doppelt bauen)

| Pfad | Fakt | Schicksal |
|---|---|---|
| `crates/updater/src/install.rs:34` `UPDATE_PUBLIC_KEY`, `:48` `fetch_manifest`, `:79` `download_update` (reqwest, Fortschritt), `:121` `verify_update` (minisign, signierter Trusted Comment bindet die Version), `:260` `record_check_now`, `:266` `should_auto_check` | Download- und Signaturmuster der App-Updates; `latest.json` auf GitHub Releases; Abhängigkeiten `reqwest` (rustls), `minisign-verify`, `tar`, `flate2` | Muster und Abhängigkeiten wiederverwenden; **kein** Import von `labonair-updater` in `extensions-core` (eigener Schlüssel, eigener Kommentarvertrag) — kleine, eigene `verify_index`-Funktion mit `minisign-verify` |
| `.github/workflows/{ci.yml,release.yml,advisories.yml}`, `scripts/package-macos.sh` | Signieren von Release-Artefakten, Secrets in CI | Vorbild für die Registry-CI; **nicht** ändern (Release/Signing: Nutzer fragen) |
| `crates/extensions-ui` Marketplace-Hülle (Teil 1 V5) | Leerzustand "not available yet" | wird gefüllt (REG-5) |
| `crates/extensions-core` Manifest, Consent, State (Teil 1) | `StoredSource::Registry { version, sha256 }` | wird genutzt |
| `docs/product.md:18,54` | "Marketplace ... nicht freigegeben" | REG-0 aktualisiert auf die Nutzerentscheidung vom 2026-12-22 samt Review-Hinweis |
| `crates/filesystem/src/paths.rs` | `data_dir()` | Cache liegt unter `<data_dir>/extensions/cache/` |
| `crates/updater/src/install.rs` Bundle-Entpacken (`apply_macos_update`) | tar.gz für `.app` | nicht wiederverwenden (anderer Zweck); gemeinsame Entpack-Regeln aus Teil 3 "Archiv entpacken" |

## Architektur

**Zwei Repos, klar getrennt.**
1. **Registry-Repo** `labonair-extensions` (neu, lokal unter `~/Developer/active/labonair-extensions/`):
```
extensions/
  themes/<id>.json          # Eintrag je Extension, Bereich = Art
  icon-themes/<id>.json
  languages/<id>.json
  language-servers/<id>.json
  keymaps/<id>.json
  snippets/<id>.json
  code/<id>.json
.github/workflows/validate.yml   # PR: Eintrag prüfen, Artefakt bauen, Kommentar mit Ergebnis
.github/workflows/publish.yml    # main: Index + Artefakte bauen, signieren, veröffentlichen
.github/PULL_REQUEST_TEMPLATE.md, CODEOWNERS, README.md, CONTRIBUTING.md, SECURITY.md
denylist.json                     # gesperrte Ids/Versionen mit Grund
```
Ein **Eintrag** ist ein kleiner Zeiger:
```json
{ "id": "nord-theme", "repository": "https://github.com/someone/labonair-nord", "rev": "<40 hex SHA>", "path": "" , "kind": "theme" }
```
2. **Der Index** (Erzeugnis der `publish`-CI, nicht von Hand gepflegt), veröffentlicht als Release-Assets des Registry-Repos (Tag `index-<YYYYMMDDHHMM>`, zusätzlich Spiegel auf dem Branch `index` für stabile URLs):
   - `index-meta.json` (winzig): `{ "schema": 1, "generatedAt": "...", "sha256": "<des index.json.gz>", "size": 123456, "count": 842 }`, signiert in `index-meta.json.minisig`.
   - `index.json.gz`: alle Einträge (Kurzform, siehe Datenmodell).
   - `packages/<id>-<version>.tar.gz`: das gebaute Paket (Extension-Ordner, nur erlaubte Dateien).
   - `readmes/<id>.md`: die README (für Lazy-Laden), maximal 256 KiB.
   - Die Trusted-Comment-Zeile der Signatur nennt `labonair-extensions-index <sha256 des index.json.gz>` (bindet die Signatur an den Inhalt, Muster `signed_version_comment`).

**App-Seite.**
- `labonair-extensions-core`: Index-Typen, Suche, Versionsvergleich, `verify_index`, Entpacken, Installationsplan (reine Logik, testbar mit lokalen Dateien).
- `labonair-extensions` (GPUI): `RegistryClient` (HTTP mit `reqwest`, Hintergrund-Tasks, injizierbare Basis-URL für Tests), Cache, Installationsablauf, Update-Check.
- `labonair-extensions-ui`: Marketplace-Seite, Detail, Installations-Dialog (Zustimmung aus Teil 1/2/3).

Datenfluss: `Marketplace öffnen -> index-meta.json holen (klein) -> sha256 gleich dem Cache? ja: Cache nutzen / nein: index.json.gz holen, sha256 prüfen, Signatur prüfen, Cache ersetzen -> lokal suchen -> Auswahl -> readmes/<id>.md lazy -> Installieren -> Artefakt holen, sha256 prüfen, entpacken, Zustimmung, aktivieren`.

Invarianten: **R1** Nichts wird vor erfolgreicher Signatur- und Hash-Prüfung ausgewertet oder entpackt. **R2** Ein fehlgeschlagener Abruf verändert Cache und installierte Pakete nicht. **R3** Die App fragt nie nach einer Extension, die der Nutzer nicht ausgewählt hat. **R4** Installation ist atomar: temporäres Verzeichnis plus Rename; ein Abbruch hinterlässt nichts.

Verworfene Varianten: Index als Git-Repo durchsuchen (Tausende Dateien, GitHub-API-Limits); Code der Extensions im Registry-Repo (Review-Last, Größe); automatisches Nachziehen der "neuesten" Version (kein unveränderlicher Stand); eigener Server (Betriebslast, Konten).

## Sicherheitsregeln

1. **Signatur zuerst.** `index-meta.json` und `index.json.gz` werden mit dem eingebauten öffentlichen Schlüssel geprüft; fehlende, leere, ungültige oder nicht zum Inhalt passende Signatur ist ein harter Fehler (kein Rückfall auf unsignierte Daten). Das Alter wird nicht als Sicherheitsmerkmal gewertet; zusätzlich merkt sich die App `generatedAt` des zuletzt akzeptierten Index und **lehnt einen älteren ab** (Rollback-Schutz).
2. Jedes Artefakt: Größe laut Index nicht überschreiten (Abbruch beim Überschreiten, höchstens 64 MiB), sha256 gegen den Index, danach erst Entpacken (Regeln aus Teil 3 "Archiv entpacken": keine Pfad-Ausbrüche, keine Symlinks/Hardlinks, Zähler 2000 Dateien / 64 MiB entpackt je Paket).
3. Das entpackte Manifest muss **zur Index-Zeile passen** (Id, Version, Art, Berechtigungsliste/Consent-Hash); sonst Abbruch ("package does not match the index").
4. Alle Verbindungen **https**; Redirects nur auf https; Zeitgrenze 15 s je Anfrage, Gesamtgrenze Artefakt 120 s; keine Cookies; `User-Agent: labonair/<version>` ohne weitere Daten (keine Nutzer-, Maschinen- oder Projektinformationen in Anfrage, Header oder URL).
5. **Denylist:** `denylist.json` (im Index eingebettet): Id, optional Versionsbereich, Grund. Eine installierte, gesperrte Extension wird beim nächsten Abgleich **deaktiviert** (`Disabled(Blocked)`) mit Notification und Grund; Installation wird verweigert.
6. Pakete der Art `code` aus der Registry werden vom Client erst akzeptiert, wenn Teil 2 EXC-2 umgesetzt ist (Feature-Gate im Code über das Vorhandensein der Berechtigungsprüfung, nicht über ein Flag); davor Anzeige "Requires a newer Labonair".
7. Registry-Daten sind Fremdtext (Teil 1 Sicherheitsregel 6). README wird nie als HTML gerendert, Bilder und Links der README werden **nicht** automatisch geladen; Links öffnen nur nach Klick im Browser (`https` only, Bestätigung "Open <host>?").
8. Die App speichert aus der Registry nichts außerhalb des Cache- und Extensions-Ordners.
9. Der Cache ist nicht vertrauenswürdig: Beim Laden wird Signatur und Hash erneut geprüft (billig, 1 Datei).

## Datenmodell

```rust
// labonair-extensions-core
pub struct IndexMeta { pub schema: u32, pub generated_at: String /* RFC3339 */, pub sha256: String, pub size: u64, pub count: u32 }

pub struct IndexEntry {
    pub id: ExtensionId, pub name: String, pub kind: KindTag,           // theme | icon-theme | keymap | snippets | language | language-server | code
    pub version: Version, pub description: String, pub authors: Vec<String>, pub license: String,
    pub repository: Url, pub rev: String,                                // Herkunft (Anzeige, Review)
    pub updated_at: String, pub min_app_version: Option<Version>, pub platforms: Option<Vec<Platform>>,
    pub tags: Vec<String>,                                               // aus dem Manifest (max 8, je 24 Zeichen); für language*: Sprach-Ids
    pub languages: Vec<String>,                                          // nur language / language-server
    pub consent: Vec<ConsentItem>,                                       // abgeleitet in der CI, Anzeige vor dem Download
    pub risk: Risk,                                                      // höchste Stufe
    pub artifact: Artifact { url: Url, sha256: String, size: u64 },
    pub readme: Option<Artifact>, pub icon: Option<Artifact>,
}
pub struct Index { pub schema: u32, pub generated_at: String, pub entries: Vec<IndexEntry>, pub denylist: Vec<Denied> }
pub struct Denied { pub id: ExtensionId, pub versions: Option<VersionReq>, pub reason: String }

pub enum InstallPlan { Fresh(IndexEntry), Update { from: Version, to: IndexEntry } }
```

Cache auf Platte (`<data_dir>/extensions/cache/`, `0700`/`0600`):
```
index-meta.json      index.json.gz     index-meta.json.minisig     etag.json (optional)
readmes/<id>-<version>.md     icons/<id>-<version>.png     downloads/<id>-<version>.tar.gz.part
```
`StoredSource::Registry { version, sha256 }` (Teil 1) kommt in `state.json` hinzu, plus `installed_at`.

## Verhalten

**R-V1 Registry-Eintrag (PR-Pflichten, `CONTRIBUTING.md` im Registry-Repo).** Ein PR **ändert genau eine Datei** unter `extensions/<bereich>/<id>.json` (oder ändert `rev`). Feld `kind` muss zum Bereich passen. Die Id gehört der ersten Person, die sie registriert (CODEOWNERS pro Datei auf den PR-Autor; Änderungen später nur von dieser Person oder einem Maintainer). `repository` ist `https://github.com/...`, öffentlich, mit OSI-Lizenz. Texte Englisch. Keine Binärdateien im Extension-Repo außer PNG-Icon, README-Bilder und bei Sprachen WASM (nur falls Teil 3 LNG-9 aktiv).

**R-V2 CI `validate` (bei PR).** Schritte (Reihenfolge fix): (1) genau eine Eintragsdatei geändert, JSON passt zum Schema; (2) Repo bei `rev` klonen (flach, ohne Submodule, ohne Hooks, keine Skripte des Repos ausführen); (3) `extension.json` am Pfad lesen; Check mit demselben Code wie die App: `labonair ext check <dir>` (Teil 1 CLI) -> Fehler = Fehlschlag; (4) Id = Dateiname, Art = Bereich, Version höher als die veröffentlichte (falls es eine gibt), Lizenz erlaubt (Allowlist: `MIT`, `Apache-2.0`, `BSD-2-Clause`, `BSD-3-Clause`, `ISC`, `MPL-2.0`, `GPL-3.0-or-later`, `GPL-3.0-only`, `LGPL-3.0-or-later`, `Unlicense`, `CC0-1.0`, `CC-BY-4.0` für reine Themes); (5) Paket bauen (`labonair ext pack`: nur erlaubte Dateien, deterministische tar.gz mit sortierten Einträgen, Zeitstempel 0, Besitzer 0) und Größen/Dateizahl prüfen; (6) für `code`: Berechtigungsliste samt Risiko, Label `permissions:high`/`permissions:critical` und Kommentar mit der Liste, **Diff** gegen die zuletzt veröffentlichte Version; für `language-server`: Programm, Download-URLs (https, Host GitHub-Releases oder explizit begründet), sha256-Angaben, Label `runs-program`; (7) Download-URLs der Server werden von der CI geladen und gegen `sha256` geprüft (Fehlschlag bei Abweichung); (8) Ergebnis als PR-Kommentar (ein Kommentar, wird aktualisiert). Die CI führt **niemals** Code aus dem Extension-Repo aus.

**R-V3 CI `publish` (bei Merge auf `main`).** Baut für alle Einträge Pakete (nur geänderte neu, Rest aus dem letzten Index übernommen), liest README und Icon, erzeugt `index.json.gz` (sortiert nach Id, stabil), `index-meta.json`, signiert beide mit dem geheimen Schlüssel aus dem CI-Secret `REGISTRY_SIGNING_KEY` (Trusted Comment wie in "Architektur"), veröffentlicht Release `index-<Zeitstempel>` und aktualisiert den Branch `index` (nur `index-meta.json`, `.minisig`, `index.json.gz`). Alte Releases werden nicht gelöscht.

**R-V4 Marketplace-Seite (Zustand "Marketplace").**

```
+-------------------------------------------------------------------------------+
| Extensions            [ Installed ] [ Marketplace ]                    [⟳ Refresh] |
| [ Search the marketplace…               ]  Kind: [All v]  Sort: [Relevance v]    |
|-------------------------------------+-----------------------------------------|
|  Nord                    Theme      |  Nord                         v1.2.0      |
|  Arctic colour theme   by Name      |  Theme · by Name · MIT · updated 2026-12-20 |
|  ─────────────────────────────      |  Arctic colour theme with two variants.    |
|  Taplo        Language server  ⚠    |  [ Install ]                              |
|  TOML language server  by Name      |  ── Permissions ───────────────────────   |
|  …                                  |  none                                      |
|                                      |  ── README ───────────────────────────    |
|                                      |  (lädt…)                                   |
+-------------------------------------------------------------------------------+
| Offline · showing index from 2026-12-29 12:00                                    |
```
- Beim ersten Öffnen: Hinweis-Bildschirm "The Marketplace loads a list of extensions from github.com. Nothing is sent about you or your projects." mit `Load marketplace` (Einwilligung je App-Installation, gespeichert als `extensions.registryConsent` in `state.json`, nicht als Setting) und `Not now`. Danach öffnet sich der Marketplace direkt.
- Beim Öffnen: gecachten Index sofort anzeigen (falls vorhanden), im Hintergrund `index-meta.json` prüfen; ist `sha256` neu, Index laden und die Liste ohne Sprung aktualisieren. Ohne Cache und ohne Netz: Fehlerzustand "Cannot reach the marketplace" mit `Retry`.
- **Lokale Suche:** Tokens aus Name, Id, Beschreibung, Tags, Sprachen; Rangfolge: exakte Id > Name-Präfix > Name-Token > Tag/Sprache > Beschreibung; Gleichstand nach `updated_at` absteigend; Filter nach Art; Suchergebnis in unter 10 ms bei 5000 Einträgen. Zeilen zeigen Name, Kurzbeschreibung, Autor, Art, Risikomarke (`⚠` ab `Medium`), "Installed"/"Update available".
- **Detail:** Name, Version, Autor, Lizenz, Repository-Link (Klick: öffnet nach Bestätigung im Browser), Aktualisiert-Datum, Beschreibung, Berechtigungen (aus `consent`, Texte wie Teil 2 V5), README (Lazy-Laden von `readmes/<id>.md`, Cache, Klartext bzw. Markdown wie Teil 1 V5), Aktion `Install`/`Update`/`Uninstall`/`Enable`.
- **Installieren:** Zustimmungsdialog (Teil 1 V6, bei Server mit Download Teil 3 V13) **vor** dem Download des Artefakts nur mit den Index-Angaben; nach `Allow and Enable`: Artefakt laden (Fortschritt), prüfen (Sicherheitsregeln 2 und 3), entpacken (R4), `state.json` schreiben, Host-Scan, Verteilung. Bei Abweichung zwischen Index-`consent` und echtem Manifest: Abbruch.
- **Aktualisieren:** `Update` zeigt Versionsänderung und **neue oder erweiterte Berechtigungen** hervorgehoben; ohne Änderung der Berechtigungsliste reicht ein Bestätigen, mit Änderung ist der Zustimmungsdialog erneut nötig (Teil 1 Sicherheitsregel 4). Das alte Paket bleibt bis zum erfolgreichen Austausch aktiv; Rollback bei Fehler (R4).
- **Tab "Installed" Erweiterung:** Pakete mit Quelle Registry zeigen "Update available" und `Update`; "Update all" in der Kopfzeile bei mindestens einem Update (je Paket eigener Dialog nur, wenn nötig).

**R-V5 Update-Prüfung.** Manuell über `Refresh`/`extensions::CheckForUpdates`; automatisch beim App-Start nur, wenn `extensions.checkForUpdates` an ist **und** die Einwilligung (R-V4) erteilt wurde **und** der letzte Check mindestens 24 h zurückliegt (Muster `should_auto_check`/`record_check_now` im Updater). Ergebnis: Zähler am Tab-Titel ("Extensions (2)") ist **nicht** erlaubt (keine neue Chrome-Spur); stattdessen **eine** Notification "N extension updates available" mit Aktion `Review` (öffnet Tab), höchstens einmal je neuer Indexversion.

**R-V6 Denylist-Abgleich.** Bei jedem erfolgreichen Indexladen: installierte Registry-Pakete gegen `denylist` prüfen; Treffer -> `Disabled(Blocked)` plus Notification (Titel `Extension "<name>" was blocked`, Text = Grund, Aktion `Uninstall`). Lokale (nicht aus der Registry stammende) Pakete mit gesperrter Id werden nur gewarnt, nicht deaktiviert.

**R-V7 Commands (Namespace `extensions::`, Erweiterung von Teil 1 V10).**

| Id | Titel | Argumente | Verhalten |
|---|---|---|---|
| `extensions::Install` | Extensions: Install… | `extension` (Id) | öffnet Marketplace-Detail und den Dialog; Automation: `denied` (Zustimmung nur UI) |
| `extensions::Update` | Extensions: Update… | `extension?` | wie oben |
| `extensions::UpdateAll` | Extensions: Update All | | alle mit Update, jeweils Dialog bei Berechtigungsänderung |
| `extensions::CheckForUpdates` | Extensions: Check for Updates | | Index laden und vergleichen (nur nach Einwilligung) |
| `extensions::Browse` | Extensions: Browse Marketplace | `query?`, `kind?`, `language?` | öffnet Tab auf Marketplace mit Filter (Verwendung: Dropdown "Find language servers…") |

**R-V8 Entwickler-Werkzeuge.** `labonair ext check <dir>` (Teil 1) und neu `labonair ext pack <dir> [-o <file>]` (deterministisches Paket wie in R-V2 (5); schreibt nur die Ausgabedatei; erlaubte Dateien: `extension.json`, vom Manifest genannte Pfade, `README.md`, `LICENSE*`, `icon.png` und Endungen `.json .jsonc .scm .lua .luau .md .png .svg .txt` (`.wasm` nur mit Teil 3 LNG-9); alles andere ist ein Fehler, keine stille Auslassung) und `labonair ext new <kind> <id>` (Gerüst mit Manifest und README im aktuellen Ordner, bricht ab, wenn der Zielordner existiert). `labonair ext install <dir>` ist **nicht** Teil dieser Spec (lokale Installation = Ordner nach `<config_dir>/extensions/` legen).

**R-V9 Kompatibilität.** Index-`schema` größer als bekannt: Marketplace zeigt "Update Labonair to use the marketplace" (nur Anzeige, nichts anderes bricht). Einträge mit `min_app_version` über der App oder anderer Plattform sind sichtbar, aber nicht installierbar, mit Grund.

## Einstellungen

| Ort | Schlüssel | Typ | Standard |
|---|---|---|---|
| Settings › General › Updates (Nutzer-Scope) | `extensions.checkForUpdates` | bool | `false` |

Registrierung nach `docs/settings.md` (typisierte Definition, Beschreibung "Check the extension marketplace for updates at startup. Contacts github.com once a day."). Die Basis-URL der Registry ist **keine** Einstellung (Konstante `REGISTRY_BASE_URL`; Tests injizieren). `registryConsent` und die übrigen Registry-Zustandswerte liegen im Abschnitt `registry` von `state.json` (Teil 1 `StateFile`), nicht in den Settings; der Rollback-Schutz (`last_generated_at`) liegt dort, nicht im Cache, damit das Löschen des Caches ihn nicht aufhebt.

## Einstiege

Tab Extensions › Marketplace; Palette (`extensions::Browse`, `Install`, `Update`, `UpdateAll`, `CheckForUpdates`); Dropdown "Find language servers…" (Teil 3); Notification-Aktion `Review`; CLI `labonair ext pack|new`.

## Berechtigungen, Datenschutz, Leistung

- Netz nur nach Einwilligung; Anfrage enthält nichts außer dem Pfad, `User-Agent: labonair/<version>` (Sicherheitsregel 4).
- `index.json.gz`: Ziel unter 1 MiB je 1000 Einträge (Kurzfelder, ohne README); `index-meta.json` unter 1 KiB.
- Marketplace öffnet in unter 100 ms mit Cache (Index wird im Hintergrund geparst; UI zeigt Liste, sobald fertig; Parsen 5000 Einträge unter 50 ms); Suche unter 10 ms.
- Keine Daten über installierte Extensions verlassen den Rechner.

## Randfälle (Verhalten festgelegt)

| Fall | Verhalten |
|---|---|
| Kein Netz, Cache vorhanden | Cache anzeigen, Hinweis "Offline · showing index from <Zeit>" |
| Kein Netz, kein Cache | Fehlerzustand mit `Retry` |
| Signatur ungültig / fehlt | Index verwerfen, Cache behalten (R2), Fehlertext "The marketplace index could not be verified."; kein Rückfall |
| Index älter als zuletzt akzeptiert (Rollback) | verwerfen, Hinweis wie oben ("older than the one already trusted") |
| sha256 des Index weicht von `index-meta` ab | Abbruch, wie Signaturfehler |
| Artefakt zu groß / Hash falsch / Archiv unsicher | Abbruch, Fehlertext im Dialog, nichts installiert |
| Manifest im Paket ≠ Index-Zeile | Abbruch "package does not match the index" |
| Installierte Version neuer als Index | kein Update angeboten (Downgrade nur manuell durch Deinstallieren/Neuinstallieren) |
| Extension-Id existiert lokal als Ordner (Local) | Installation verweigert: "A local extension with this id exists. Remove or rename its folder first." |
| Update schlägt nach Austausch beim Laden fehl (Manifest ungültig) | Rollback auf die alte Version (altes Verzeichnis bleibt bis zum erfolgreichen Scan als `.<id>.previous`, wird danach gelöscht) |
| Plattform nicht unterstützt | nicht installierbar, Grund sichtbar |
| `min_app_version` zu hoch | nicht installierbar, Grund sichtbar |
| Gesperrte Id | Installation verweigert mit Grund |
| README fehlt / Download scheitert | Detail zeigt "No README"; Installation unbeeinflusst |
| Mehrere Installationen gleichzeitig | seriell, eine Warteschlange; zweite Installation derselben Id wird abgewiesen |
| App wird während einer Installation beendet | temporäre Verzeichnisse werden beim nächsten Start gelöscht (`.part`, `.installing-<id>`, `.<id>.previous`, `.user-init.staging`; alle mit führendem Punkt, damit der Scan sie überspringt) |
| Index enthält doppelte Ids | erster Eintrag gewinnt, Rest ignoriert (CI verhindert das; Client ist robust) |
| Eintrag der Art `code` vor EXC-2 | sichtbar, nicht installierbar ("Requires a newer Labonair") |
| Konflikt Sprach-Id / Server-Id mit installierten Paketen | Installation erlaubt; Konflikte behandeln Teil 3 (Warnung im Detail) |
| Registry-Basis-URL nicht erreichbar mit HTTP 4xx/5xx | wie "kein Netz", Statuscode im Fehlertext |

## Integration in den Code (verbindlich)

- **`crates/extensions-core`**: neue Module `index.rs` (Typen, `search`, Kompatibilität), `registry_verify.rs` (`verify_index_meta`, `verify_index`, Rollback-Vergleich; Schlüssel kommt injiziert, die Konstante `REGISTRY_PUBLIC_KEY` liegt in `labonair-extensions`), `package.rs` (`pack` deterministisch, `unpack_safe` nach Teil 3), `plan.rs` (`InstallPlan`). Abhängigkeiten: `minisign-verify`, `sha2`, `tar`, `flate2`, `semver` (im `Cargo.lock` vorhanden, aber **keine Workspace-Dependencies**: in `[workspace.dependencies]` eintragen, den Updater darauf umstellen), **kein** `reqwest` im Core.
- **`crates/extensions`**: `RegistryClient` (reqwest mit rustls wie im Updater; Basis-URL injiziert), `RegistryCache`, Installationsablauf mit `InstallTransaction` (R4), Update-Check, Denylist-Abgleich, Registrierung von `extensions::Install/Update/UpdateAll/CheckForUpdates/Browse`.
- **`crates/extensions-ui`**: Marketplace-Seite, Detail, Einwilligungsbildschirm, Offline-Zustand, "Update all"; verwendet `ui-kit`-Bausteine (Liste, Suchfeld, Badge, `select_popover` für Filter, `state_notice`/`state_screen` für Zustände).
- **`crates/cli`**: `ext pack`, `ext new` (GPUI-frei).
- **Settings**: `extensions.checkForUpdates` in `crates/settings-content` und `crates/settings-ui` (Seite General › Updates; vorhandene Updater-Zeilen als Muster).
- **Registry-Repo** (neu, lokal, siehe "Regeln"): Verzeichnisse und Dateien nach "Architektur"; `validate.yml` und `publish.yml` laden das Werkzeug `labonair` (Rust-Binary der CLI) über `cargo install --git https://github.com/Snenjih/Labonair --locked labonair-cli --rev <commit-sha>` mit gepinntem Commit (CLI ist GPUI-frei; der Platzhalter `<commit-sha>` wird vom Nutzer nach der ersten Veröffentlichung gesetzt, kein `main`, kein Tag, der ohne Release nicht existiert), prüfen mit `jq` und dem CLI. Alle Aktionen in den Workflows werden mit SHA gepinnt; da das Auflösen der SHAs Netz braucht, stehen in REG-1 Platzhalter `<pin-sha:actions/checkout>` mit dem Hinweis "vor der ersten Veröffentlichung pinnen", und ein Skript `scripts/check-pins.sh` im Registry-Repo schlägt fehl, solange Platzhalter vorkommen (Release-Gate des Nutzers, nicht Teil von REG-1 "Fertig"). Berechtigungen der Workflows minimal (`contents: read`, `pull-requests: write` nur für den Kommentar-Job, `contents: write` nur in `publish`). Secrets nur in `publish`.
- **Docs** in diesem Repo: `docs/extensions.md` (Abschnitt "Marketplace": Eintragsformat, Indexformat, Signatur, Cache), `docs/security.md` (Abschnitt "Extension registry": Vertrauensmodell, Review als Grenze, Denylist, Rollback-Schutz, "no telemetry"), `docs/product.md` (Marketplace jetzt freigegeben unter diesen Regeln), `docs/registries.md`, `docs/release.md` (Ergänzung: Registry-Schlüssel erzeugen und aufbewahren, Anleitung für den Nutzer; **keine** Änderung an Release- oder Signing-Workflows der App), `docs/lint-rules.md`.
- **ADR 0029** "Extension registry and index" (neu): Signaturpflicht, Rollback-Schutz, Index-/Eintragsformat nur als Verweis auf `docs/extensions.md`, Review als Sicherheitsgrenze, Einwilligung vor Netzkontakt, Code-Pakete erst mit Berechtigungsprüfung.
- Texte Englisch; Repo-Dateien des Registry-Repos Englisch.

## Algorithmen im Detail

**Indexladen (idempotent, R1 bis R2).**
1. `GET <base>/index-meta.json` und `.minisig` (klein). Signatur prüfen (Schlüssel + Trusted Comment-Format). Schema und `generated_at` lesen; ist `generated_at` kleiner als der gespeicherte Höchststand: verwerfen.
2. Ist `meta.sha256` gleich dem Hash des gecachten `index.json.gz` und der Cache-Hash bei Start geprüft: fertig (nur `generated_at`-Höchststand aktualisieren).
3. Sonst `GET <base>/index.json.gz` (Größe gegen `meta.size`, max 16 MiB), sha256 gegen `meta.sha256`; entpacken (gzip-Bombe: Obergrenze 64 MiB entpackt), parsen (`serde`, `deny_unknown_fields` **nicht** hier: unbekannte Felder werden ignoriert, damit neue Indexfelder alte Clients nicht brechen; Pflichtfelder fehlen = Eintrag verworfen und gezählt).
4. Atomar in den Cache schreiben (temp + rename, Reihenfolge: `index.json.gz`, `index-meta.json.minisig`, `index-meta.json`).
Fehler in jedem Schritt ändern den Cache nicht.

**Versionen.** SemVer; `Update` angeboten, wenn Index-Version > installierte; Vorabversionen (`-rc`) nur anbieten, wenn die installierte Version selbst eine ist.

**Deterministisches Paket (`pack`).** Dateien rekursiv sortiert nach Pfad (UTF-8-Bytes), nur reguläre Dateien, keine versteckten Dateien außer `.gitkeep`, keine Pfade `.git/`, `node_modules/`, `target/`; tar-Header: mtime 0, uid/gid 0, Modus `0644` (Dateien) / `0755` (Ordner; ausführbare Server-Skripte gibt es nicht, Binaries kommen über `download`), gzip Stufe 9, Header ohne Zeitstempel. Ausgabe-Hash zweimal erzeugen muss gleich sein (Test).

**Suche.** Tokens = kleingeschriebene Wörter aus der Anfrage (Trennzeichen: Leerraum, `-`, `_`, `.`). Score je Eintrag: exakte Id 1000; Name beginnt mit Anfrage 500; jedes Token als Name-Wort 200; Tag oder Sprache 100; Beschreibung 20; alle Tokens müssen irgendwo treffen, sonst kein Treffer. Sortierung: Score absteigend, `updated_at` absteigend, Id aufsteigend. Leere Anfrage: nach `updated_at` absteigend.

## Prüfstellen

Muster: `crates/updater/src/install.rs` Tests ab Zeile 285 (nur Signatur und Schlüssel; ein lokaler Test-HTTP-Server existiert **nicht** und wird neu gebaut: `tokio::net::TcpListener` auf `127.0.0.1:0`, Hilfsmodul in `labonair-extensions`) und der Signaturtest (`verify_update` mit erzeugtem Schlüsselpaar; Guard-Test auf `UPDATE_PUBLIC_KEY`).

1. Signatur: gültig; falscher Schlüssel; manipulierter Inhalt; falscher Trusted Comment; fehlende Signatur; Rollback (älteres `generated_at`).
2. Index-Parser: unbekannte Felder werden ignoriert, fehlende Pflichtfelder verwerfen den Eintrag, doppelte Ids, Schema zu neu.
3. Suche: Rangfolge, Filter, Leistung (5000 synthetische Einträge unter 10 ms Median, großzügig 50 ms Schwelle).
4. Installation gegen lokalen Server: Erfolg (Theme), Hash falsch, Größe überschritten, Archiv mit `../`, Manifest ≠ Index-Zeile, Abbruch mitten im Download (nichts bleibt), gleichzeitige Installation derselben Id.
5. Update: Berechtigungsliste gleich (Bestätigung), erweitert (erneuter Dialog), Fehler nach Austausch (Rollback), Downgrade nicht angeboten.
6. Denylist: Installation verweigert, installierte Extension wird `Disabled(Blocked)`.
7. Cache: Offline-Anzeige, manipulierter Cache (Hash passt nicht) wird verworfen, Neustart ohne Netz.
8. `pack`: deterministisch, Ausschlusslisten, Größengrenzen.
9. Einwilligung: ohne Einwilligung kein HTTP-Request (Zähler am Testserver bleibt 0), Standard `extensions.checkForUpdates` = false.
10. UI-Zustände (`TestAppContext`): Einwilligung, Liste, Detail mit Risikomarke, Offline, Fehler, Update-Hervorhebung.
11. Registry-Repo (lokal, ohne Netz): `validate`-Logik als Skript `scripts/validate-entry.sh` mit Beispiel-Einträgen (gültig; falsche Art; Lizenz nicht erlaubt; zwei Dateien geändert) — Beispiele als Fixtures im Registry-Repo, Ausführung per `bash scripts/validate-entry.sh fixtures/...` (dort dokumentiert).

## Arbeitspakete

- [ ] **REG-0 Entscheidung dokumentieren und ADR.** `docs/product.md` nur die Marketplace-Klauseln (Zeilen 18 und 54; die lokalen Extensions hat Teil 1 EXT-0 schon angepasst) auf die Nutzerentscheidung (2026-12-22: GitHub-Registry per PR, signierter Index, Review als Grenze) bringen; ADR 0029 schreiben; `docs/security.md` Abschnitt "Extension registry" (Vertrauensmodell). Erfüllt: Entscheidungen 1 bis 3, 6 (Grundlage). **Fertig, wenn** `scripts/check.sh` grün ist, ADR 0029 nur existierende Dinge nennt und `grep -n "not approved\|nicht freigegeben" docs/product.md` nichts mehr zum Marketplace findet.
- [ ] **REG-1 Registry-Repo lokal anlegen.** Ordner `~/Developer/active/labonair-extensions/` (`git init`, kein Remote): Struktur, `README.md`, `CONTRIBUTING.md`, `SECURITY.md`, `CODEOWNERS`, PR-Template, Workflows `validate.yml`/`publish.yml` (R-V2, R-V3), `scripts/validate-entry.sh`, Fixtures, `denylist.json` (leer), ein Beispiel-Eintrag unter `extensions/themes/` mit Platzhalter-Repository. **Nichts pushen, kein `gh`.** Erfüllt: Entscheidungen 1, 2, R-V1 bis R-V3. **Fertig, wenn** `bash scripts/validate-entry.sh` auf den Fixtures die erwarteten Ergebnisse liefert (gültig: Exit 0; die drei fehlerhaften: Exit 1 mit Grund), `actionlint` (falls installiert, sonst `yamllint`; sonst im Protokoll "nicht verifizierbar") die Workflows akzeptiert und `git -C ~/Developer/active/labonair-extensions status` einen sauberen ersten Commit zeigt.
- [ ] **REG-2 Index, Signatur, Paketbau (Core).** `index.rs`, `registry_verify.rs`, `package.rs` (`pack`, `unpack_safe`), CLI `ext pack` und `ext new`, Suche (Algorithmus). Erfüllt: Sicherheitsregeln 1 bis 3, 9, R-V8, Suche. **Fertig, wenn** `cargo test -p labonair-extensions-core` Prüfstellen 1, 2, 3 und 8 grün meldet und `cargo run -p labonair-cli -- ext pack <temp-paket>` zweimal hintereinander dieselbe sha256 ausgibt.
- [ ] **REG-3 Client, Cache, Einwilligung.** `RegistryClient`, `RegistryCache`, Einwilligung (`state.json`), Indexladen nach "Algorithmen", Offline, Setting `extensions.checkForUpdates`, Update-Check (R-V5). Erfüllt: Entscheidung 3, R-V5, Sicherheitsregeln 4, 8, 9. **Fertig, wenn** `cargo test -p labonair-extensions` Prüfstellen 1 (Client-Seite), 7 und 9 grün meldet (Request-Zähler 0 ohne Einwilligung).
- [ ] **REG-4 Installieren, Aktualisieren, Denylist.** `InstallTransaction`, Zustimmung vor Download aus Index-`consent`, Abgleich Manifest/Index, Update mit Rollback, Denylist-Abgleich, Commands R-V7 (außer UI-Teile), Server-Download-Haken aus Teil 3 LNG-8 anschließen (falls umgesetzt; sonst Server-Pakete in der Registry erst nach LNG-8 anbieten, Gate wie Sicherheitsregel 6). Erfüllt: Entscheidung 5, R-V4 (Installieren/Aktualisieren), R-V6, Sicherheitsregeln 2, 3, 5, 6. **Fertig, wenn** `cargo test -p labonair-extensions` Prüfstellen 4, 5 und 6 grün meldet und ein Test ein Theme-Paket vom lokalen Testserver installiert, es in `ThemeStore::list_themes` erscheint und nach `extensions::Uninstall` verschwindet.
- [ ] **REG-5 Marketplace-UI.** Seite, Detail, Lazy-README, Filter, Sortierung, Offline- und Fehlerzustände, Update-Hervorhebung, "Update all", Einwilligungsbildschirm, `extensions::Browse` mit Filtern (inklusive Anbindung "Find language servers…" aus Teil 3). Erfüllt: Entscheidungen 4 und 5 (UI), R-V4, Einstiege. **Fertig, wenn** `cargo test -p labonair-extensions-ui` Prüfstelle 10 grün meldet und im laufenden Fenster (`scripts/dev.sh`, Registry-Basis-URL auf einen lokalen Testserver per Test-/Debug-Konstruktor, nicht per Nutzereinstellung) Liste, Suche "nord", Detail mit README und Installieren eines Theme-Pakets funktionieren (Sichtprüfung; sonst "nicht verifizierbar").
- [ ] **REG-6 Dokumentation und Schutz.** `docs/extensions.md` (Marketplace), `docs/registries.md`, `docs/release.md` (Schlüssel-Anleitung für den Nutzer), `docs/lint-rules.md` (Regeln: `extensions-core` ohne `reqwest`; Test "leerer Schlüssel erzeugt keinen Netzzugriff"; kein Netz in `check.sh`), Aufräumen. Erfüllt: Grundsätze. **Fertig, wenn** `scripts/check.sh` grün ist und der Test "`LABONAIR_DEV_REGISTRY` wird im Release-Profil nicht ausgewertet" sowie der Test "leerer Schlüssel -> kein Netzzugriff" bestehen (beide laufen im normalen `cargo test`, ohne `--release`).

## Abdeckung

| Auftrag, Verhalten, Randfall | Pakete |
|---|---|
| Entscheidung 1 (GitHub-Repo, PR) | REG-0, REG-1 |
| Entscheidung 2 (Bereiche je Art) | REG-1 |
| Entscheidung 3 (Index, Cache) | REG-2, REG-3 |
| Entscheidung 4 (README) | REG-5 |
| Entscheidung 5 (Verwalten, Berechtigungen vorab) | REG-4, REG-5 |
| Entscheidung 6 (Themes u. a. über dieselbe Registry) | REG-4 (Theme-Test), REG-1 |
| R-V1 bis R-V3 | REG-1 |
| R-V4 | REG-4, REG-5 |
| R-V5 | REG-3 |
| R-V6 | REG-4 |
| R-V7 | REG-4, REG-5 |
| R-V8 | REG-2 |
| R-V9 | REG-3, REG-5 |
| Sicherheitsregeln 1, 9 | REG-2, REG-3 |
| Sicherheitsregeln 2, 3, 5, 6 | REG-4 |
| Sicherheitsregeln 4, 7, 8 | REG-3, REG-5 |
| Randfälle | REG-3 bis REG-5 (Prüfstellen 4 bis 10) |

## Feature-Parität (bei Umbauten)

Nicht zutreffend (neue Fähigkeit). Unverändert bleiben: `labonair-updater` und `latest.json`-Ablauf (keine Änderung an Release/Signing der App), `UPDATE_PUBLIC_KEY`.

## Ausführung

- Stand steht in Häkchen, Protokoll und `git log`, so ist ein Lauf wiederaufnehmbar.
- Je Paket: umsetzen, "Fertig, wenn" ausführen, Checks grün, Häkchen, Protokollzeile, Commit `extensions-registry: <ID> <Titel>` (REG-1 im Registry-Repo, die übrigen in diesem Repo). Kein Push.
- Lücke: konservativste Variante bauen, "Annahme: …" protokollieren.
- Anhalten bei Datenverlust-, Sicherheits- oder Berechtigungsfragen, bei Unumkehrbarem oder nach außen Gerichtetem (Repo anlegen, Push, Secrets, Release) und wenn die Spec dem Code grundlegend widerspricht.
- Am Ende prüft ein frischer Agent gegen die Spec (PASS/FAIL). Nach zwei FAIL in Folge anhalten.
- Letzte Zeile: `SPEC-DONE extensions-registry` oder `SPEC-BLOCKED <Grund>`.

## Neue Ideen (später)

- Extension-Packs und Empfehlungen je Workspace (nur Hinweis).
- Index-Sharding und Delta-Updates, falls der Index über mehrere MiB wächst.
- Reproduzierbare Builds der Artefakte durch einen zweiten Builder; Sigstore/Attestations statt eines einzelnen Schlüssels.
- Kuratierte Kategorien, "Verified publisher"-Kennzeichen, Melde-Button (öffnet vorbefülltes GitHub-Issue).
- Installation per Deep-Link `labonair://extension/<id>` (öffnet nur das Detail, nie ein stilles Installieren).

## Protokoll

| Datum | Paket | Entscheidung oder Annahme | Grund | Beleg | Ergebnis |
|---|---|---|---|---|---|
