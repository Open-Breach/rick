# ext-action-rename — Deutsch. Anrede: du.

rename-bulk-rename = Mehrere umbenennen…
rename-select-the-entries-to-rename-first = zuerst die Einträge zum Umbenennen auswählen
rename-local-only = das geht nur in einem Ordner auf einem lokalen Datenträger
rename-rename = Umbenennen
rename-pattern = Muster
rename-find = Suchen
rename-replace-with = Ersetzen durch
rename-find-is-a-regular-expression = Suchtext ist ein regulärer Ausdruck
rename-case = Schreibweise
rename-numbering-starts-at = Nummerierung beginnt bei
rename-name-taken = „{ $name }“ gibt es schon; nichts wurde umbenannt
rename-name-refused = „{ $name }“ ist kein Name, den dieser Datenträger annimmt; nichts wurde umbenannt
rename-not-put-back = Das Umbenennen ist fehlgeschlagen, und diese Einträge haben ihren alten Namen nicht zurück: { $names }
rename-name-too-long = der Name ist zu lang für diesen Datenträger
rename-name-character = dieser Datenträger erlaubt kein „{ $character }“ in einem Namen
rename-name-ending = auf diesem Datenträger kann ein Name nicht mit einem Punkt oder Leerzeichen enden
rename-name-reserved = diesen Namen hält Windows für ein Gerät frei
rename-entries = { $count ->
    [one] Einen Eintrag
   *[other] { $count } Einträge
} umbenennen
rename-undo = Rückgängig: { $step }
rename-find-hint = zu ersetzender Text
rename-replace-hint = $1 für eine Gruppe
rename-case-keep = Beibehalten
rename-case-lower = kleinbuchstaben
rename-case-upper = GROSSBUCHSTABEN
rename-case-title = Wortanfänge Groß
rename-bad-pattern = das Muster ist ungültig: { $error }
rename-name-empty = der Name ist leer
rename-name-separator = ein Name kann kein Trennzeichen enthalten
rename-not-a-name = kein gültiger Name
rename-name-twice = zwei Einträge bekämen diesen Namen
rename-name-of-another = ein anderer Eintrag hat diesen Namen

# Das Plugin selbst, unter Erweiterungen und in den Einstellungen.
plugin-action-rename-name = Mehrere umbenennen
plugin-action-rename-description = Benennt viele Dateien auf einmal um: mit einem Muster aus Name, Endung, Zähler und Datum, mit Suchen und Ersetzen samt regulären Ausdrücken und mit geänderter Groß- und Kleinschreibung. Die Vorschau zeigt jeden neuen Namen, und ein einziges Rückgängig nimmt alles zurück.
