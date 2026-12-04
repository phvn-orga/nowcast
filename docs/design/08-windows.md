# nowcast sous Windows

nowcast tourne sous Windows avec le même protocole, les mêmes briques et le même
plugin Claude Code que sous Linux, et sans geste de l'utilisateur : une session
d'agent trouve le service connecté, à l'ouverture de session comme après des
semaines sans redémarrer. Ce document dit ce qui change. Tout ce qu'il ne mentionne
pas vaut tel quel sur les deux systèmes.

Les faits marqués « vérifié » l'ont été sur une machine Windows 11 sans droits
d'administration, le 2026-12-03.

## Décisions prises

### Organisation du code

- **Le système se choisit une fois, en amont.** Chaque partie qui dépend du système
  (transport, identité du pair, lancement des briques, démarrage du service,
  répertoires, trousseau, recherche des programmes, sources de la brique system)
  expose une interface commune, un trait Rust, et en a deux implémentations
  complètes, chacune dans son module : `linux` et `windows`. Dans chaque crate
  concernée, le module est choisi à la compilation, à un seul endroit
  (`#[cfg(target_os = ...)]` sur sa déclaration), et le reste du code ne connaît que
  l'interface. Les dépendances propres à un système se déclarent par cible dans
  `Cargo.toml`.
- **Pas de `cfg` dans le code métier.** Les routes, le routeur, les sessions, le
  superviseur, la collecte et la publication des briques sont écrits une fois, sans
  aucun test de système. Une différence de comportement entre les systèmes passe par
  l'interface, jamais par une condition au milieu d'une fonction.
- **Deux implémentations lisibles plutôt qu'une seule qui bifurque.** Le code Linux
  actuel devient l'implémentation `linux`, déplacée sans être réécrite ;
  l'implémentation `windows` se lit seule, sans connaître la première. Une partie
  commune aux deux ne remonte dans le code partagé que si elle l'est vraiment.
- **La brique system en est le cas type.** Ses sources (processus, mémoire, disques,
  GPU, réseau, capteurs) sont un trait, avec un module de sources par système ;
  l'échantillonnage, les seuils et la publication restent communs et ignorent d'où
  viennent les mesures.
- **Les tests suivent la même règle.** Les suites partagées (conformance, brique de
  test, bout en bout) passent par les mêmes interfaces ; un test qui n'a de sens que
  sur un système est déclaré pour ce système seul.

### Transport

- **Un socket Unix, comme sous Linux.** Windows prend en charge `AF_UNIX` depuis
  Windows 10 1803. Le plugin Claude Code parle au service par `$.http.fetch` avec
  `socketPath`, l'API des mods de Claude Code, qui atteint un socket Unix sous
  Windows (vérifié, chemin écrit avec `\` ou avec `/`) et refuse un named pipe,
  qu'elle prend pour un emplacement réseau (vérifié). Les routes, le flux SSE et les
  corps ne changent pas (`03-contrats.md`).
- **Le socket est `%LOCALAPPDATA%\nowcast\nowcast.sock`.** `%LOCALAPPDATA%` n'est
  accessible qu'à l'utilisateur, au système et aux administrateurs (vérifié). Sous
  Windows, se connecter à un socket Unix demande le droit d'écriture sur son fichier,
  et le créer celui d'écrire dans son répertoire (selon Microsoft, non vérifié avec un
  second compte) : un autre compte ne peut ni s'y connecter ni le créer à la place du
  service. Le service crée `nowcast\` avec une ACL réservée à l'utilisateur, comme le
  `0700` du répertoire sous Linux. Un chemin de socket tient en 107 octets : au-delà,
  le service s'arrête avec un message qui dit de raccourcir le chemin par
  `NOWCAST_SOCKET`.
- `NOWCAST_SOCKET` et `--socket` désignent le socket, avec le même ordre de
  recherche que sous Linux ; le chemin par défaut se calcule de `LOCALAPPDATA`, que
  le plugin lit dans l'environnement de l'agent.
- **Côté Rust, un socket Unix asynchrone passe par `uds_windows` et `async-io`**,
  reliés à tokio par `tokio_util::compat` : ni tokio ni mio ne gèrent encore
  `AF_UNIX` sous Windows, et `std` ne le fait qu'en nightly. hyper 1 sert le service
  par ce pont (vérifié). Il demande deux enveloppes, l'une donnant `AsSocket` au
  listener, l'autre marquant le flux `IoSafe`. Quand `std` stabilisera son socket
  Unix Windows, le module `windows` du transport pourra s'y appuyer.

### Identité du pair

- **Le PID du client vient du système**, par l'ioctl `SIO_AF_UNIX_GETPEERPID` du
  socket (vérifié : le PID rendu est celui du client). Cet ioctl est défini dans
  `afunix.h` et employé par d'autres projets (zbus), mais Microsoft Learn ne le
  documente pas ; il rend aussi un nombre d'octets écrits nul à tort sur plusieurs
  versions de Windows, que le code ne vérifie donc pas.
- **Un handle remplace le `pidfd`.** Le service ouvre aussitôt un handle sur ce
  processus. Tant qu'il le tient, le PID ne peut pas être réutilisé, et l'attente sur
  le handle signale la mort du processus, même tué de force. Entre la lecture du PID
  et l'ouverture du handle, le client peut mourir et son PID passer à un autre
  processus : un processus créé après l'acceptation de la connexion est donc écarté.
- **La remontée des ancêtres vérifie la date de création.** Windows donne le PID du
  parent, mais un parent mort peut avoir laissé son PID à un autre processus. Un
  maillon n'est retenu que si le parent a été créé avant son enfant ; sinon la
  remontée s'arrête et le processus est son propre ancrage, comme sous Linux quand un
  maillon ne se vérifie pas. La date vient de `GetProcessTimes`, précise à 100 ns :
  celle de `sysinfo` est à la seconde, et un parent et son enfant y ont couramment la
  même (vérifié).
- **`anchor_start` prend l'heure de création Windows**, la même que celle de la
  remontée ; une brique la compare à celle qu'elle lit par la même source
  (`03-contrats.md`).
- **Les motifs des types de client couvrent les chemins Windows.** Le chemin de
  l'exécutable est comparé avec des `/` et sans tenir compte de la casse, Windows ne
  la distinguant pas. La déclaration de Claude Code ajoute le motif de son
  installation native sous Windows (`*/.local/bin/claude.exe`).
- Comme sous Linux, cette identité sert à router, pas à authentifier (voir
  `00-cadrage.md`, « Limite assumée de la sécurité »).

### Démarrage

- **Le client relance le service, pas Windows.** Windows n'a pas d'activation par
  socket, et le planificateur de tâches ne relance pas un processus mort en cours de
  route : un service tué de force le reste (vérifié, sa relance « en cas d'échec » ne
  s'est pas déclenchée). Tout client qui ne trouve pas le service le lance donc, puis
  se connecte : l'outil en ligne de commande le fait avant chaque commande, et le
  plugin passe par lui, puisqu'il lance déjà `nowcast --json watch`. Un plantage, un
  arrêt forcé, une mise à jour ou une mise en veille ne demandent donc aucun geste :
  la connexion suivante remet le service en route.
- **Le lancement passe par une tâche planifiée**, que `nowcast setup` enregistre
  pour l'utilisateur sans droits d'administration (vérifié), et que le client exécute
  à la demande (`schtasks /run`, vérifié sans droits d'administration, le service
  répond aussitôt). La tâche apporte ce qu'un lancement direct par le client
  n'apporte pas : le service tourne hors de l'arbre de processus du client, n'est pas
  emporté avec lui, et une seule instance démarre quand deux clients le demandent en
  même temps (instances multiples `IgnoreNew`, vérifié : une seule instance). Le
  service vérifie aussi en démarrant qu'aucun autre ne répond déjà sur le socket.
- **Une tâche par utilisateur.** La tâche se range dans un dossier `\nowcast\` du
  planificateur et porte le SID de l'utilisateur pour nom. Chaque compte Windows de
  la machine a ainsi la sienne, qui lance son propre service : une tâche au nom fixe
  à la racine serait commune à tous, et le `setup` d'un compte remplacerait celle
  d'un autre.
- **Les réglages de la tâche sont posés par `setup`**, ceux par défaut ne convenant
  pas : pas de limite de durée (72 h par défaut), démarrage et maintien sur batterie
  (refusés par défaut). La tâche n'a pas de déclencheur : seuls les clients
  l'exécutent.
- **Le démarrage a son propre délai, avant celui de la requête.** Un client qui ne
  trouve pas le service exécute la tâche et attend que le service réponde, dans un
  délai propre au démarrage ; la requête part ensuite, avec le délai entier qu'a
  toute requête pour obtenir sa réponse. Un démarrage à froid, ou un démarrage après
  un `reload`, ne prend ainsi rien sur le temps de réponse de la requête.
- **Le service s'arrête après 60 s sans client**, comme sous activation par socket
  sous Linux (`03-contrats.md`) : le client le relance à la connexion suivante. Le
  chemin du démarrage sert ainsi à chaque relance, au lieu de n'être éprouvé qu'au
  premier démarrage d'une session Windows.
- **Un exécutable de service sans console**, `nowcastd.exe`, livré à côté de
  `nowcast.exe`. Un programme console lancé par une tâche ouvre une fenêtre dans la
  session de l'utilisateur (vérifié) ; un exécutable du sous-système « windows » de
  Rust (`#![windows_subsystem = "windows"]`) n'en a aucune. Il lance le même code de
  service que `nowcast daemon`, et la tâche le lance directement : arrêter la tâche
  l'arrête lui-même (vérifié).
- **Un arrêt propre passe par le socket.** Sans console, le service ne reçoit ni
  Ctrl+C ni signal, et Windows tue les applications à la fermeture de la session.
  `nowcast reload`, et une mise à jour, demandent l'arrêt au service par le socket et
  attendent qu'il ait quitté ; le client suivant le relance. À la fermeture de la
  session, l'arrêt est brutal : les briques meurent avec le service (voir
  « Briques »), et rien d'autre n'est à rendre.
- **`nowcast reload` démarre un service arrêté.** Il arrête le service s'il tourne,
  puis exécute la tâche et attend que le nouveau réponde. Sous Linux, un service
  arrêté n'est pas réveillé (`02-clients.md`), systemd tenant le socket ; sous
  Windows, rien ne le tient, et les clients relancent de toute façon le service à
  la demande : le démarrer tout de suite ne change rien pour eux. L'aide de la
  commande le dit sous Windows.
- **Les journaux du service vont dans un fichier**, sous `%LOCALAPPDATA%\nowcast\`,
  faute de console et à la place du journal de systemd, avec une rotation et la
  trace d'une panique, la sortie d'erreur n'allant nulle part.
- `nowcast status` interroge le service et la tâche, là où il parle à systemd sous
  Linux.

### Briques

- **Une brique native se lance depuis `nowcast.exe`**, l'exécutable console rangé à
  côté de l'exécutable du service, là où Linux passe par `/proc/self/exe`. Le service
  ne relance pas son propre exécutable : sans console, une brique héritée de lui
  n'aurait pas de console à transmettre aux programmes qu'elle lance, et chacun en
  ouvrirait une, visible.
- **Les briques se lancent sans fenêtre** (`CREATE_NO_WINDOW`) : une brique lancée
  sans ce drapeau par un service sans console ouvre sa fenêtre, visible (vérifié).
  Les programmes qu'elle lance (`gh`, `az`, `ssh`, `nvidia-smi`) héritent de sa
  console cachée.
- **Un job object remplace le groupe de processus.** Le superviseur place chaque
  brique dans un job object avant de lui envoyer `hello`, et les processus qu'elle
  lance y entrent avec elle ; arrêter la brique termine le job. Le job meurt avec le
  service : une brique ne lui survit jamais, même s'il est tué de force. La séquence
  d'arrêt est celle de `03-contrats.md` : `shutdown` et fin de l'entrée standard,
  puis fin du job.
- **Le service et ses briques sont de la même version.** Sous Linux, `/proc/self/exe`
  le garantit même après une mise à jour. Sous Windows, un exécutable en cours ne peut
  pas être remplacé : une mise à jour arrête d'abord le service (voir
  « Distribution »), et le service suivant lance les briques du même `nowcast.exe`.
- **Les programmes se cherchent comme Windows les cherche.** `Command::new("az")` ne
  trouve que `az.exe`, alors que certains outils s'installent en `.cmd` : la recherche
  suit `PATHEXT`, et un `.cmd` se lance avec ses arguments échappés pour `cmd.exe`.
  Le contrôle « exécutable » de `nowcast bricks` et des déclarations suit la même
  règle, faute de bit d'exécution.
- **claude-code** lit les mêmes fichiers, aux mêmes chemins relatifs au profil de
  l'utilisateur (`.claude\`, `.claude.json`), qui sous Windows prend la place de
  `HOME`.
- **forge** range ses jetons dans le Gestionnaire d'identification de Windows au lieu
  du trousseau Secret Service. Elle appelle `gh`, `az` et `ssh`, disponibles sous
  Windows.
- **system** publie le même schéma, avec ses sources Windows dans un module à part
  et la table ci-dessous. Une mesure dont Windows n'a pas de source est absente de
  ses événements, comme une mesure qu'une machine Linux ne fournit pas ; le schéma
  le permet déjà.
- **Activer une brique reste poser un lien symbolique** dans le répertoire des
  déclarations. Sous Windows, créer un lien sans droits d'administration demande le
  mode développeur, absent par défaut ; sans lui, `nowcast` dit quoi faire au lieu
  d'échouer en silence.

### Les sources de la brique system

Les sources telles que le module `windows` de la brique les lit :

| Domaine | Source Windows |
|---|---|
| CPU, mémoire, swap | `sysinfo`, comme sous Linux |
| Charge | aucune : `sysinfo` répond `Unsupported`, `load` est absent |
| GPU, liste | SetupAPI, classe des cartes graphiques : une carte NVIDIA se reconnaît à son fabricant PCI (`VEN_10DE`) et prend son adresse PCI de son bus, de son numéro de périphérique et de sa fonction, son nom de sa description |
| GPU NVIDIA, mesures | `nvidia-smi`, installé avec le pilote, même requête que sous Linux, lancé seulement si une carte NVIDIA est listée |
| GPU AMD et autres | inconnue : ces GPU sont absents sous Windows tant que leur source n'a pas été vérifiée sur une machine équipée (voir « À trancher ») |
| Disques | compteurs de performance `PhysicalDisk`, lus bruts : octets lus et écrits, temps d'activité déduit de `% Idle Time` ; le nom d'un disque est celui de son instance de compteur, son numéro suivi des lettres de ses volumes (`0 C:`) |
| Systèmes de fichiers | `sysinfo` : volumes fixes et amovibles, une entrée par point de montage, espace total et libre |
| Interfaces | API IP Helper (`GetIfTable2`) : état, octets, erreurs et paquets écartés, dans les deux sens ; une interface est physique quand elle est adossée à un matériel et n'est pas la vue d'un pilote filtre |
| Wi-Fi | inconnue : `wifi` est absent sous Windows tant que sa source n'a pas été vérifiée sur une machine en Wi-Fi (voir « À trancher ») ; une interface Wi-Fi se reconnaît quand même à son type |
| Sondes | `IcmpSendEcho2`, sans privilège |
| Passerelle | la route IPv4 par défaut de plus faible métrique, celle de la route plus celle de son interface comme Windows les classe, parmi les interfaces connectées (`GetIpForwardTable2`, `GetIpInterfaceTable`) |
| Températures | aucune source générale : `sysinfo` ne trouve aucun capteur et la classe WMI des zones thermiques répond « non pris en charge » ; seule celle du GPU NVIDIA reste, par `nvidia-smi` |
| Pression | aucune : Windows n'a pas d'équivalent de PSI, `pressure` est absent |
| Arbre de processus | `sysinfo` pour la liste des processus et leurs parents seulement ; puis, par un handle sur chaque processus de l'arbre, date de création et temps CPU (noyau et utilisateur) par `GetProcessTimes`, mémoire par `GetProcessMemoryInfo` |

- **La mémoire d'un processus est son working set privé** : ses pages privées
  présentes en mémoire, le pendant des pages anonymes résidentes que `anon_mib`
  compte sous Linux.
- **Les compteurs de performance se nomment en anglais** (`PdhAddEnglishCounter`) :
  leurs noms sont traduits dans un Windows qui n'est pas en anglais, où
  `\PhysicalDisk(_Total)\...` est introuvable (vérifié sur un Windows en français).

Limites connues :

- **Le domaine PCI est supposé `0000`.** SetupAPI donne le bus, le périphérique et
  la fonction, pas le domaine : l'identifiant d'une carte hors du premier domaine ne
  correspondrait pas à celui que donne `nvidia-smi`, et la carte serait publiée sans
  mesures.
- **`suspended` vaut toujours `false`.** Le module ne lit pas l'état d'alimentation
  des cartes : une carte endormie est interrogée comme une autre par `nvidia-smi`.
- **L'espace libre d'un système de fichiers ignore les quotas.** C'est l'espace
  libre du volume, pas ce que l'utilisateur peut encore y écrire comme sous Linux :
  un quota de disque n'y est pas retranché.
- **Un processus né et mort entre deux lectures ne compte pas.** Windows ne garde
  pas, chez un parent, le temps CPU des enfants qu'il a attendus, le pendant de
  `cutime` et `cstime` : le temps d'un processus apparu et disparu entre deux
  lectures est perdu pour l'arbre.

### Répertoires

- **Tout va dans `%LOCALAPPDATA%\nowcast\`** : configuration, déclarations des
  briques et des types de client, données, état, socket et journaux. Ce répertoire
  ne suit pas l'utilisateur d'une machine à l'autre, contrairement à `%APPDATA%` :
  le socket, l'état et les liens des briques sont propres à la machine.
- **Les variables `XDG_*` sont ignorées sous Windows.** Le service, lancé par le
  planificateur, ne les voit pas, alors qu'un client lancé depuis Git Bash les voit
  souvent : les suivre ferait chercher au client et au service deux répertoires
  différents.
- **Les répertoires sont l'une des interfaces par système**, partagée par le service,
  l'outil en ligne de commande et les briques, qui la recodent aujourd'hui chacune.

### Clients

- Le plugin Claude Code accepte un chemin de socket Windows là où il exigeait un
  chemin absolu Unix, calcule le chemin par défaut depuis `LOCALAPPDATA`, découpe
  `PATH` sur le séparateur du système, et ne suppose plus `sh` ni les chemins Unix de
  la configuration de git.
- L'outil en ligne de commande est le même binaire, avec les mêmes commandes.

### Distribution

- **Une archive dans la même release.** La release construit aussi
  `x86_64-pc-windows-msvc`, publiée en `nowcast-<version>-x86_64-pc-windows-msvc.zip`
  (`nowcast.exe` et `nowcastd.exe`) avec sa somme sha256, à côté du binaire Linux.
  Le runtime C est lié statiquement : aucune dépendance à installer. La formule
  Homebrew reste propre à Linux.
- **Une mise à jour arrête le service avant de remplacer les exécutables**, que
  Windows refuse de remplacer en cours d'exécution, puis le client suivant le relance.
  Le catalogue qui installe nowcast suit cet ordre.
- **La CI construit et teste aussi sous Windows** : le workspace Rust et les tests du
  plugin, pour qu'une régression se voie avant une release.

## Alternatives écartées

- **Un named pipe** : le seul transport local de Node sous Windows, mais l'API des
  mods de Claude Code le refuse (vérifié).
- **Un service permanent, relancé par Windows** : le planificateur ne relance pas un
  processus mort en cours de route (vérifié), et un service lancé une fois par
  session n'éprouve son démarrage qu'à ce moment-là.
- **Un service lancé directement par le client** : il ferait partie de l'arbre du
  client et deux clients simultanés se disputeraient le démarrage. Passer par la tâche
  règle les deux.
- **Un service Windows** : il tourne hors de la session de l'utilisateur, sous un
  autre compte, et son installation demande les droits d'administration.
- **Une tâche « exécutée même si l'utilisateur n'est pas connecté »** (connexion S4U) :
  l'enregistrer sans droits d'administration est refusé (vérifié).
- **`nowcast daemon` derrière `conhost.exe --headless`** : aucune fenêtre, mais
  arrêter la tâche ne tue que `conhost`, et le service continue, orphelin, sans
  recevoir aucun signal de console (vérifié). L'option `--headless` de `conhost`
  n'est pas non plus documentée pour cet usage.
- **Un manifeste winget** : publié dans un dépôt tiers, avec une revue à chaque
  version. L'archive de release suffit à un catalogue de machines qui l'installe.

## Découpage

Le portage suit les vagues de `04-decoupage.md` :

```
Vague W0 : les frontières, sans changer le comportement Linux
  un trait par partie qui dépend du système, le code Linux actuel déplacé dans
  les modules `linux` derrière ces traits (le BorrowedFd du trait d'identité
  devient une poignée propre au système), anchor_start par système, fin de
  l'entrée standard des briques, dépendances par cible, tests propres à un
  système déclarés pour lui, job CI Windows qui compile le workspace
        │
        ▼
Vague W1 (parallèle)
  ├─ transport : socket Unix par uds_windows et async-io, ACL du répertoire
  ├─ identité du pair : ioctl du PID, handle, remontée par date de création
  ├─ démarrage : tâche planifiée et ses réglages, relance par le client,
  │  nowcastd sans console, arrêt par le socket, journal dans un fichier
  ├─ superviseur : nowcast.exe, lancement sans fenêtre, job object, recherche
  │  des programmes
  ├─ répertoires : %LOCALAPPDATA%\nowcast
  ├─ plugin Claude Code : chemin du socket, PATH, git, sh
  └─ brique claude-code, brique forge (Gestionnaire d'identification),
     brique de test
        │
        ▼
Vague W2
  ├─ brique system : sources Windows
  ├─ release : archive Windows, mise à jour par arrêt du service
  └─ tests de bout en bout sous Windows, plugin compris
```

## À trancher

- **La source du Wi-Fi.** Aucune machine en Wi-Fi n'a servi au relevé : en attendant,
  `wifi` est absent sous Windows. La piste est l'API WLAN (`WlanQueryInterface`,
  `WlanGetNetworkBssList`), avec une contrainte connue : depuis la version d'automne
  2024 de Windows 11, ses appels qui touchent au BSSID, dont ceux-là, répondent
  `ERROR_ACCESS_DENIED` tant que l'utilisateur n'a pas autorisé la localisation aux
  applications de bureau
  ([Microsoft](https://learn.microsoft.com/en-us/windows/win32/nativewifi/wi-fi-access-location-changes)).
  À vérifier sur une machine en Wi-Fi : ce que l'on obtient avec et sans
  l'autorisation, et si le signal en dBm, que publie la brique, s'y lit.
- **La source des GPU AMD et des autres marques.** Aucune carte AMD n'a servi au
  relevé : en attendant, ces GPU sont absents sous Windows. La piste est celle des
  compteurs de performance `GPU Engine` (utilisation) et `GPU Adapter Memory`
  (mémoire), communs à toutes les marques, lus sur une carte NVIDIA seulement. À
  vérifier sur une machine équipée d'une autre carte.
- **L'ioctl du PID n'est pas documenté par Microsoft.** S'il disparaissait, le
  service ne pourrait plus rattacher une connexion à son ancrage. Aucune autre source
  du PID d'un client de socket Unix n'est connue sous Windows ; à surveiller, et à
  remplacer si `std` en fournit une en stabilisant son socket Unix.
