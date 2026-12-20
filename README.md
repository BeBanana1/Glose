# Glose

Client [DeepL](https://www.deepl.com/) léger pour Windows 11, écrit en Rust avec [Slint](https://slint.dev/).

Glose reste discret dans la zone de notification. Sélectionne du texte n'importe où, appuie sur un raccourci, et la traduction apparaît dans un petit popup à côté du curseur.

> Glose n'est pas un produit officiel de DeepL. Il utilise l'[API DeepL](https://developers.deepl.com/) avec ta propre clé.

## Fonctionnalités

- **Traduction de la sélection** avec un raccourci global (Ctrl+Alt+D par défaut, modifiable).
- **Traduction en direct** pendant que tu modifies le texte source.
- **Langue de secours** : si le texte est déjà dans la langue cible, il est traduit vers une autre langue (par exemple FR → EN et EN → FR).
- **26 langues cibles**, bouton pour inverser le sens, bouton pour copier le résultat.
- **Interface Windows 11** : thème Fluent clair ou sombre, coins arrondis, fond Acrylic translucide.
- **Léger** : environ 30 Mo de RAM au repos, popup pré-chargé pour une ouverture instantanée, connexion HTTPS réutilisée.
- **Lancement au démarrage de Windows** (option).
- **Clé API stockée de façon sûre** dans le Gestionnaire d'identification Windows.

## Prérequis

- Windows 11 (fonctionne aussi sur Windows 10, sans le fond translucide).
- Une clé API DeepL. L'offre **API Free** (gratuite, avec un quota mensuel de caractères) suffit pour un usage personnel. Elle est distincte de l'abonnement DeepL Pro grand public : crée-la sur [deepl.com/pro-api](https://www.deepl.com/pro-api).

## Utilisation

1. Lance `Glose.exe`. Au premier lancement, les paramètres s'ouvrent : colle ta clé API et clique sur **Enregistrer**.
2. Sélectionne du texte dans n'importe quelle application, puis appuie sur **Ctrl+Alt+D**.
3. Le popup s'ouvre près du curseur avec la traduction. Tu peux modifier le texte source, changer de langue ou copier le résultat.
4. **Échap** ou un clic ailleurs ferme le popup, sauf s'il est épinglé (📌).

Si rien n'est sélectionné, Glose traduit le contenu du presse-papiers. Relancer `Glose.exe` alors qu'il tourne déjà réaffiche simplement le popup. Clic gauche sur l'icône de la zone de notification pour l'ouvrir, clic droit pour le menu (paramètres, quitter).

### Paramètres

- **Clé API DeepL** : les clés gratuites finissent par `:fx` et sont détectées automatiquement.
- **Langue de secours** : utilisée quand le texte est déjà dans la langue cible.
- **Raccourci** : clique dessus puis appuie sur la nouvelle combinaison (Ctrl, Alt ou Win + lettre, chiffre, Espace ou F1-F12). Échap annule. Attention, sur un clavier AZERTY, AltGr équivaut à Ctrl+Alt.
- **Lancer au démarrage de Windows** : Glose démarre alors caché dans la zone de notification.

### Où sont stockées les données

| Donnée | Emplacement |
|---|---|
| Clé API | Gestionnaire d'identification Windows, entrée `Glose/DeepL-API-Key` |
| Langues et raccourci | `%APPDATA%\Glose\config.json` |
| Démarrage automatique | `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`, valeur `Glose` |

## Compilation

Il faut [Rust](https://rustup.rs/) (toolchain MSVC) et les outils de compilation C++ de Visual Studio.

```powershell
cargo build --release
```

L'exécutable est produit dans `target\release\glose.exe`.

Si le chemin du projet est très long, le linker peut échouer avec l'erreur `LNK1104`. Dans ce cas, pointe `CARGO_TARGET_DIR` vers un dossier au chemin court.

## Structure du code

| Fichier | Rôle |
|---|---|
| `ui/app.slint` | L'interface : vue traduction et vue paramètres |
| `src/main.rs` | Zone de notification, raccourci global, logique du popup, thread réseau |
| `src/deepl.rs` | Client de l'API DeepL |
| `src/win.rs` | Utilitaires Win32 : copie de la sélection, position, fond Acrylic, identifiants, démarrage automatique |

## Licence

Le code de Glose est sous licence [MIT](LICENSE).

Glose utilise [Slint](https://slint.dev/), distribué sous sa propre licence (GPLv3, licence Royalty-free ou licence commerciale). Si tu distribues Glose, vérifie que ton usage respecte la licence de Slint que tu choisis.
