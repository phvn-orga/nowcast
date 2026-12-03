# nowcast sous Windows

nowcast tourne sous Windows avec le même protocole, les mêmes briques et le même
plugin Claude Code que sous Linux. Ce document dit ce qui change. Tout ce qu'il ne
mentionne pas vaut tel quel sur les deux systèmes.

## Décisions prises

### Organisation du code

- **Le système se choisit une fois, en amont.** Chaque partie qui dépend du système
  (transport, identité du pair, lancement des briques, démarrage, répertoires,
  trousseau, sources de la brique system) expose une interface commune, un trait
  Rust, et en a deux implémentations complètes, chacune dans son module : `linux` et
  `windows`. Le module est choisi à la compilation, à un seul endroit
  (`#[cfg(target_os = ...)]` sur la déclaration du module), et le reste du code ne
  connaît que l'interface.
- **Pas de `cfg` dans le code métier.** Les routes, le routeur, les sessions, le
  superviseur, la collecte et la publication des briques sont écrits une fois, sans
  aucun test de système. Une différence de comportement entre les systèmes passe par
  l'interface, jamais par une condition au milieu d'une fonction.
- **Deux implémentations lisibles plutôt qu'une seule qui bifurque.** Le code Linux
  actuel devient l'implémentation `linux`, déplacée sans être réécrite ; l'implémentation
  `windows` se lit seule, sans connaître la première. Une partie commune aux deux ne
  remonte dans le code partagé que si elle l'est vraiment.
- **La brique system en est le cas type.** Ses sources (processus, mémoire, disques,
  GPU, réseau, capteurs) sont un trait, avec un module de sources par système ;
  l'échantillonnage, les seuils et la publication restent communs et ignorent d'où
  viennent les mesures.

### Transport

- **Un named pipe, pas un socket Unix.** Le plugin Claude Code tourne dans Node, dont
  le module `net` ne fait d'IPC locale sous Windows que par named pipe (« supports IPC
  with named pipes on Windows, and Unix domain sockets on other operating systems »).
  Le service, l'outil en ligne de commande et le plugin parlent donc HTTP/1.1, le flux
  SSE compris, sur un named pipe. Les routes et les corps ne changent pas
  (`03-contrats.md`).
- **Un pipe par utilisateur**, dont le nom porte le SID de l'utilisateur :
  `\\.\pipe\nowcast-<SID>`. L'espace des named pipes est commun à la machine ; le SID
  évite qu'un compte trouve le pipe d'un autre à la place du sien.
- **L'équivalent du `0600`.** Le service crée le pipe avec une ACL qui ne donne accès
  qu'à son utilisateur, et en exige la première instance
  (`FILE_FLAG_FIRST_PIPE_INSTANCE`) : si un pipe de ce nom existe déjà, il s'arrête
  au lieu de servir à côté.
- **Le client vérifie le service.** Un autre compte pourrait créer le pipe le
  premier. Avant toute requête, l'outil en ligne de commande et le plugin vérifient
  que le processus serveur du pipe appartient à leur propre utilisateur, et refusent
  sinon. Sous Linux, le répertoire privé et les droits du socket rendent ce cas
  impossible.
- `NOWCAST_SOCKET` et `--socket` désignent le pipe, avec le même ordre de recherche que
  sous Linux.

### Identité du pair

- **Le PID du client vient du pipe** (`GetNamedPipeClientProcessId`), donné par le
  système, sans que le client puisse mentir.
- **Un handle remplace le `pidfd`.** Le service ouvre aussitôt un handle sur ce
  processus. Tant qu'il le tient, le PID ne peut pas être réutilisé, et l'attente sur
  le handle signale la mort du processus, même tué de force.
- **La remontée des ancêtres vérifie la date de création.** Windows donne le PID du
  parent, mais un parent mort peut avoir laissé son PID à un autre processus. Un
  maillon n'est retenu que si le parent a été créé avant son enfant ; sinon la
  remontée s'arrête et le processus est son propre ancrage, comme sous Linux quand un
  maillon ne se vérifie pas.
- **Les motifs des types de client couvrent les chemins Windows.** Le chemin de
  l'exécutable est comparé avec des `/`, quel que soit le séparateur du système. La
  déclaration de Claude Code ajoute le motif de son installation native sous Windows
  (`*/.local/bin/claude.exe`).

### Démarrage

- **Une tâche planifiée à l'ouverture de session**, pas un démarrage à la première
  connexion : Windows n'a pas d'activation par socket. `nowcast setup` enregistre une
  tâche de l'utilisateur, déclenchée à sa connexion, qui lance `nowcast daemon` et le
  relance s'il s'arrête en erreur. Aucun droit d'administration n'est demandé.
- **Pas d'arrêt à vide par défaut.** Le service ainsi lancé tourne tant que la session
  Windows est ouverte : s'il s'arrêtait seul, personne ne le relancerait.
  `NOWCAST_IDLE_TIMEOUT` reste disponible, comme pour un service lancé à la main sous
  Linux. Les briques restent dormantes sans abonné : seul le service tourne en
  permanence.
- `nowcast status` interroge la tâche, `nowcast reload` l'arrête et la relance, là où
  ils parlent à systemd sous Linux. L'arrêt du service sur `Ctrl+C` ou à la fermeture
  de la session remplace SIGTERM et SIGINT.

### Briques

- **Une brique native reste une sous-commande du binaire**, lancée depuis le chemin de
  l'exécutable en cours (`std::env::current_exe`), là où Linux passe par
  `/proc/self/exe`.
- **Un job object remplace le groupe de processus.** Le superviseur place chaque
  brique et les processus qu'elle lance dans un job object ; arrêter la brique arrête
  le job. Le job est créé pour mourir avec le service : une brique ne survit jamais
  au service. Windows n'ayant pas d'équivalent de SIGTERM pour un processus console,
  le délai de grâce de `03-contrats.md` commence par la fermeture de l'entrée standard
  de la brique, son signal pour s'arrêter proprement.
- **claude-code** lit les mêmes fichiers, aux mêmes chemins relatifs au profil de
  l'utilisateur (`.claude/`, `.claude.json`), qui sous Windows prend la place de
  `HOME`.
- **forge** range ses jetons dans le Gestionnaire d'identification de Windows au lieu
  du trousseau Secret Service. Elle appelle `gh`, `az` et `ssh`, disponibles sous
  Windows.
- **system** publie le même schéma. Une mesure dont Windows n'a pas de source est
  absente de ses événements, comme une mesure qu'une machine Linux ne fournit pas.
  Les sources Windows de chaque mesure restent à fixer (voir « À trancher »).
- **Activer une brique reste poser un lien symbolique** dans le répertoire des
  déclarations. Sous Windows, créer un lien sans droits d'administration demande le
  mode développeur ; sans lui, `nowcast` dit quoi faire au lieu d'échouer en silence.

### Répertoires

- Les variables `XDG_CONFIG_HOME`, `XDG_DATA_HOME` et `XDG_STATE_HOME` gardent la
  priorité quand elles sont définies. Sans elles, la configuration va dans
  `%APPDATA%\nowcast`, les données et l'état dans `%LOCALAPPDATA%\nowcast`, les
  emplacements standard de Windows.

### Clients

- Le plugin Claude Code accepte un chemin de pipe là où il exigeait un chemin absolu
  Unix, découpe `PATH` sur le séparateur du système, et ne suppose plus `sh` ni les
  chemins Unix de la configuration de git.
- L'outil en ligne de commande est le même binaire, avec les mêmes commandes.

### Distribution

- **Une archive dans la même release.** La release construit aussi
  `x86_64-pc-windows-msvc`, publiée en `nowcast-<version>-x86_64-pc-windows-msvc.zip`
  avec sa somme sha256, à côté du binaire Linux. Le runtime C est lié statiquement :
  aucune dépendance à installer. La formule Homebrew reste propre à Linux.
- **La CI construit et teste aussi sous Windows**, pour qu'une régression se voie avant
  une release.

## Alternatives écartées

- **Un socket Unix sous Windows** (`AF_UNIX`, disponible depuis Windows 10 1803) :
  Node ne sait pas s'y connecter, donc le plugin non plus.
- **Un service lancé par le premier client**, puis arrêté à vide comme sous Linux :
  plus proche du comportement Linux, mais chaque client doit savoir lancer le service
  et deux clients simultanés se disputent le démarrage. La tâche planifiée est plus
  simple, au prix d'un service toujours présent.
- **Un service Windows** : il tourne hors de la session de l'utilisateur, sous un
  autre compte, et son installation demande les droits d'administration.
- **Un manifeste winget** : publié dans un dépôt tiers, avec une revue à chaque
  version. L'archive de release suffit à un catalogue de machines qui l'installe.

## Découpage

Le portage suit les vagues de `04-decoupage.md`, sur une crate à la fois :

```
Vague W0 : les frontières, sans changer le comportement Linux
  un trait par partie qui dépend du système (transport, identité, lancement des
  briques, démarrage, répertoires, trousseau, sources de system), le code Linux
  actuel déplacé dans les modules `linux` derrière ces traits (le BorrowedFd du
  trait d'identité devient une poignée propre au système), job CI Windows qui
  compile le workspace
        │
        ▼
Vague W1 (parallèle)
  ├─ transport : named pipe, ACL, première instance, vérification du serveur
  │  (service et outil en ligne de commande)
  ├─ identité du pair : PID du pipe, handle, remontée par date de création
  ├─ superviseur : exécutable courant, job object, arrêt par l'entrée standard
  ├─ setup, status, reload : la tâche planifiée
  ├─ plugin Claude Code : chemin du pipe, PATH, git, sh
  ├─ brique claude-code, brique forge (Gestionnaire d'identification),
  │  brique de test (canal de contrôle)
        │
        ▼
Vague W2
  ├─ brique system : sources Windows
  ├─ release : archive Windows
  └─ tests de bout en bout sous Windows
```

## À trancher

- **Les sources Windows de la brique system**, mesure par mesure. Pistes à vérifier
  au portage : `sysinfo` pour les processus et les disques, `nvidia-smi` (fourni avec
  le pilote Windows) pour les GPU NVIDIA, l'API WLAN pour le Wi-Fi, `IcmpSendEcho`
  pour la sonde réseau. La pression (PSI) et certains capteurs n'ont pas d'équivalent
  connu.
- **La fenêtre de la tâche planifiée.** Un programme console lancé par une tâche à
  l'ouverture de session peut ouvrir une fenêtre. Le moyen de lancer le service sans
  fenêtre reste à vérifier sur une machine.
