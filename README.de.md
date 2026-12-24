# Lacus Makro 0.1.0

[English](README.md)

Ein Windows-Makro für das Roblox-Spiel **Sol's RNG**. Fork von [MMacro](https://github.com/ManasAarohi1/MMacro)
von Manas, komplett in Rust neu geschrieben, damit es auch auf schwachen PCs wenig Leistung braucht.

**Lacudev** (Entwicklung), **Feffen94** und **möwin** (Tester). Original: Manas, @criticize., Cresqnt und Jirach1.

## Neu in 0.1.0

- Aktualisiert sich selbst von GitHub, nie während das Makro läuft. Abschaltbar unter Macro and core > Updates.
- Jede Webhook-Nachricht verlinkt dieses Projekt.
- Bug-Reports gehen auf Knopfdruck direkt an den Entwickler. Links, Passwörter, Webhooks und Accountnamen werden vorher
  entfernt.
- möwin ist neu bei den Testern.
- Fischladen: beim Auswählen eines Tranks werden mehrere Stellen versucht und mehr vom Fenster gelesen.

## Neu in 0.0.5

- Quest Board, Memory Match und Grail drücken E jetzt so, dass das Spiel es annimmt.
- Fischladen: abgeschnittene Namen werden erkannt, Punkte und Preise sicherer gelesen, und der Laden wird immer
  wieder geschlossen.
- Neue Oberfläche in Limettengrün mit Aufklappmenüs und Animationen (abschaltbar unter Macro and core > Look and
  first start).
- Anime-Intro und Quick Setup beim ersten Start, beides dort auch später noch einmal aufrufbar.
- Alle Webhooks in einer Liste unter Discord and server.
- Eigener Ordner für die Einstellungen in AppData.

## Was anders ist als bei MMacro

- **Rust statt Python**: eine einzelne exe, kein Python nötig.
- **Neue Accounts-Seite**: erkennt die offenen Roblox-Fenster selbst. Die Benutzer-ID steht in der Logdatei von
  Roblox, den Namen dazu liefert die öffentliche Profil-Abfrage von Roblox. Kein Cookie, kein Passwort.
- **Legacy accounts**: der alte Manager mit `.ROBLOSECURITY`-Cookies. Er ist aus, bis du ihn auf der Accounts-Seite
  einschaltest. Wer so ein Cookie bekommt, ist ohne Passwort im Account.
- **Mehrere Webhooks gleichzeitig** (bis zu 25), jeder auf Wunsch nur für bestimmte Nachrichten, Accounts oder Biome.
- **Fehlerberichte** werden nur verschickt, wenn du auf Send drückst. Selbst gebaute Versionen speichern sie nur als zip.

## Was es (noch) nicht gibt

- Background mode (Roblox in einer eigenen Windows-Sitzung)
- Nachladen der Aura-Liste aus dem Internet. Eine neue `auras.json` kann in
  `%LOCALAPPDATA%\LacusMakro` gelegt werden.
- Legacy: "Sign in with a browser" und "Open in a browser"

Clips sind `.avi` (MJPEG) statt `.mp4`. Discord spielt sie nicht direkt im Chat ab.

## Was man braucht

- Windows 10 oder 11 mit Microsoft Edge WebView2 (bei Windows 11 dabei)
- **Englisch als Windows-Sprache installiert** (Einstellungen > Zeit und Sprache > Sprache und Region > Englisch
  hinzufügen). Es muss nicht die Anzeigesprache sein: das Makro liest damit den englischen Text im Spiel.
- Roblox (normale App, Bloxstrap oder Fishstrap) und am besten ein Link zu einem privaten Server

## Bauen

Mit [Rust](https://rustup.rs) und den Visual Studio Build Tools (C++):

```powershell
cargo build --release
```

Die fertige Datei ist `target\release\LacusMakro.exe`.

## Mehrere Accounts

1. Auf der Seite **Accounts** "Allow several Roblox windows" einschalten, bevor Roblox offen ist.
2. Die Accounts selbst öffnen und in Sol's RNG gehen. Sie erscheinen in der Liste.
3. Beim Account, den das Makro spielen soll, auf **Main** drücken.
4. **Start** oder F1.

## Tasten

F1 startet, F2 stoppt.

## Einstellungen

Die Einstellungen und Laufwege liegen in `%APPDATA%\LacusMakro\Settings`, Logs, Statistik und Clips in
`%LOCALAPPDATA%\LacusMakro`. Einstellungen von 0.0.1 oder sonst von MMacro werden beim ersten Start übernommen, die alten
Dateien bleiben liegen. Gespeicherte Legacy-Anmeldungen von MMacro werden nicht übernommen.

## Lizenz

GNU GPL 3.0 ([LICENSE](LICENSE)). Einige Dateien stehen unter der GNU AGPL 3.0, siehe [NOTICE](NOTICE).
