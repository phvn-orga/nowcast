# Les clients

État au 2026-11-08 : architecture des clients, format du flux et déclaration de
session posés ; mod central et bibliothèque des mods vérifiés, le rechargement à chaud
et le rafraîchissement aussi en session interactive ; entrée d'un flux et mesures
des sessions Claude Code ajoutées ; abonnements nommés et gardés par le mod central ;
rôles du mod central envers la brique forge et les mods d'affichage revus le
2026-11-13 ; `nowcast live` et l'affichage de `nowcast status` ajoutés le 2026-11-16
(issue #126).

## Décisions prises

- **Le détail arrive en JSON**, tel que la brique l'a publié et que le service l'a
  vérifié (voir `01-briques.md`). Il est placé tel quel dans le champ `data` de
  l'événement, sans conversion ni base64.
- **Des clients minces : l'état vit dans le service.** Le service garde, pour chaque
  processus d'ancrage, ses abonnements et l'identifiant de session en cours, et pour
  chaque flux ses derniers événements (`03-contrats.md`, section 3). Une coupure du flux
  ne fait rien perdre dans la limite de cet historique, et au-delà le client en est
  averti (`flow-gap`). Un client ne fait que
  sept choses : déclarer sa session, s'abonner, se désabonner, lire son flux,
  demander le rafraîchissement immédiat d'un flux, de tous les flux d'une brique ou
  d'une portée qu'elle interprète, et envoyer une entrée sur un flux (voir `01-briques.md`). Le service n'exécute aucune action
  sur une source : un mod qui agit le fait lui-même (voir `01-briques.md`). Ce qui
  n'est pas dans le client n'a pas à être porté d'un agent à l'autre.
- **Pas d'abonnement sans session déclarée.** Le client déclare sa session au démarrage
  (`PUT /v1/session`, voir `03-contrats.md`), avant toute autre requête, puis à chaque
  changement (`/clear`, reprise). Un `428` en cours de session signale un service
  relancé, après un arrêt à vide par exemple : le client déclare à nouveau sa session
  et renvoie sa requête. La mort du processus d'ancrage termine tout.
- **Les abonnements suivent le processus d'ancrage, pas l'identifiant de session.** Un
  `/clear` ne coupe donc rien : le client se désabonne de ce qu'il ne veut plus. Le
  service n'a pas à deviner ce que signifie un changement de session. Un abonnement
  qui doit suivre la conversation, et non le processus, est l'affaire du client :
  c'est lui qui le déplace (plus bas, « Le mod central entre dans la conversation »).
- **Un flux par session, des requêtes en appels HTTP.** La session tient un seul flux
  ouvert, qui regroupe tous ses abonnements. S'abonner, se désabonner, demander un
  rafraîchissement, envoyer une entrée, lire la dernière valeur d'un flux ou annoncer
  un changement de session sont des appels HTTP ordinaires sur le même socket. Le service rattache
  appels et flux à la même session par leur processus d'ancrage commun (voir
  `00-cadrage.md`) : ni jeton ni identifiant de connexion à échanger.
- **Le flux est en SSE** (Server-Sent Events) sur HTTP/1.1, sur le socket Unix du
  service : une réponse HTTP qui reste ouverte. Chaque événement suit le format JSON
  de CloudEvents, l'enveloppe en attributs, le détail dans `data`. Les raisons et les
  candidats écartés sont plus bas.
- **Une requête ponctuelle « dernière valeur d'un flux »**, pour les clients qui
  lisent à un instant donné plutôt qu'en continu. Avec `after`, elle rend l'historique
  du flux après un identifiant : ce dont a besoin un client à base de hooks, ou un mod
  qui s'abonne en cours de session à un flux déjà suivi.
- **Un outil en ligne de commande fourni avec nowcast, commun à tous les agents.** Par
  exemple `nowcast watch` (tient le flux, se reconnecte), `nowcast get <flux>` (dernière
  valeur, en un appel ; avec `--after <id>`, l'historique après cet identifiant), `nowcast subscribe`, `nowcast refresh <flux>` (rafraîchissement
  immédiat, rien d'affiché en cas de succès ; `nowcast refresh --brick <nom> [--kind
  <sorte>]` pour tous les flux d'une brique), `nowcast input <flux>` (envoie le détail
  JSON lu sur l'entrée standard), `nowcast bricks enable <nom>`,
  `nowcast bricks disable <nom>` (activer ou désactiver une brique) et `nowcast bricks
  configure <nom>` (la configurer à nouveau), `nowcast status`
  (ce qui tourne, voir plus bas), `nowcast live` (ce que fait le service, en
  continu, voir plus bas), `nowcast reload` (redémarrer le service sur le
  binaire installé, voir plus bas). La reconnexion et la conduite à tenir
  quand le service est absent sont écrites une fois, là.
- **L'outil ne remplace la session de son ancrage que si on lui en donne une.** Il
  déclare sa session avant chaque commande : celle de `--session` ou de
  `NOWCAST_SESSION`, qui remplace celle de l'ancrage (le hook d'un agent passe la
  sienne, à jour après un `/clear`), sinon `cli-<pid>` avec `"replace": false`
  (`03-contrats.md`, section 3). Lancé d'un terminal, il est son propre ancrage et
  déclare donc `cli-<pid>`. Lancé de l'outil Bash d'un agent, il a l'agent pour
  ancrage et en garde la session : `nowcast status` montre toujours l'identifiant
  que l'agent a déclaré.
- **`nowcast status` dit ce qui tourne, et à quelle version.** Il affiche, lisible
  par défaut, l'état que rend `GET /v1/status` (`03-contrats.md` section 3) : la
  version du service en marche à côté de la sienne, celle du binaire installé,
  signalées quand elles diffèrent ; depuis quand le service tourne ; les briques
  activées et celles lancées ; les sessions déclarées et leurs abonnements ; les
  flux actifs. Sous `--json`, il écrit
  `{"installed": "<sa version>", "running": <la réponse de GET /v1/status>, "setup":
  "current" | "outdated" | "missing"}`,
  `running` à `null` pour un service arrêté, `setup` à `null` quand il ne peut le dire. Arrêté est un état, pas une erreur :
  status sort en 0.
- **L'affichage lisible de `nowcast status` se lit d'un coup d'œil**, dans l'esprit
  de `setup` : identifiants courts (le début d'un identifiant de session, et pas sa
  répétition dans l'identifiant d'un flux de la même session), temps relatifs
  (« il y a 3 s »), état des briques en couleur dans un terminal, flux regroupés
  sous la session qui y est abonnée. Il n'est pas un format : un programme lit
  `--json`, qui ne change pas.
- **`nowcast status` ne réveille pas un service arrêté.** Quand systemd tient le
  socket (`nowcast.socket` actif) sans que `nowcast.service` tourne, s'y connecter
  le démarrerait : status le dit arrêté sans se connecter. Sans systemd, sans unité
  socket active, ou avec un socket donné explicitement (`--socket`,
  `NOWCAST_SOCKET`, qui n'est pas celui de systemd), il se connecte directement, et
  un socket où rien n'écoute veut dire arrêté.
- **`nowcast live` montre ce que fait le service, à mesure qu'il le fait.** C'est
  une application plein écran, au clavier et à la souris, en plusieurs vues : une
  vue d'ensemble (le service et sa version, les briques activées et lancées, les
  sessions, les flux, ce qui vient de changer) ; les briques (état, pid,
  plantages, les flux que chacune sert) ; les sessions (leurs abonnements, les flux
  qu'elles reçoivent) ; les flux (leurs abonnés, leurs événements à mesure qu'ils
  arrivent) ; un événement (son détail complet, lisible).
  - **Il observe sans peser.** L'état vient de `GET /v1/status`, lu chaque seconde,
    et les événements de `GET /v1/observe` (`03-contrats.md` section 3), qui ne
    compte comme abonné nulle part et ne lance aucune brique. S'abonner comme une
    session aurait ajouté des abonnés que `live` lui-même afficherait, et ne se
    peut pas de toute façon : `GET /v1/status` donne l'identifiant d'un flux, pas
    la brique, la sorte et les paramètres qu'un abonnement demande.
  - **Il ne réveille pas un service arrêté**, comme `status`. Lancé quand systemd
    tient le socket sans que le service tourne, il dit le service arrêté et sort en
    erreur, sans ouvrir son écran. Sans systemd, ou avec un socket donné
    explicitement, il se connecte directement, et un socket où rien n'écoute veut
    dire arrêté.
  - **Il tient pendant un redémarrage, et le dit.** Quand le service disparaît en
    cours de route, un bandeau le signale ; `live` demande alors à systemd, sans
    se connecter, si le service tourne, et ne se reconnecte qu'une fois qu'il
    tourne à nouveau. Un `nowcast reload` se voit ainsi passer, et un service
    arrêté pour de bon n'est pas réveillé.
  - **Ouvert, il garde le service éveillé.** Ses connexions comptent pour l'arrêt
    à vide (`03-contrats.md` section 4) : un service lancé le reste tant qu'on le
    regarde.
  - **Il rend le terminal tel qu'il l'a trouvé** en sortant, même sur une erreur.
  - **Sans terminal, il refuse** et renvoie à `nowcast status` (un instantané) et à
    `nowcast watch` (les événements, une ligne chacun).
- **`nowcast watch` se lit par programme.** `--last-event-id <ID>` reprend le flux
  après cet identifiant : chaque événement gardé depuis, plutôt que toutes les
  dernières valeurs.
  L'identifiant à lui passer est l'`id` de l'événement CloudEvents, dans `data`, égal
  à l'`id` SSE. Sous `--json`, des lignes d'état disent aussi où en est la connexion :
  `{"status":"connected"}` à chaque connexion, la première comprise, et
  `{"status":"retrying","reason":"..."}`. Un client suit ainsi l'état du flux et
  reprend après une coupure sans analyser de messages destinés à un humain.
- **Un seul binaire, `nowcast`** : l'outil en ligne de commande, et le service sous la
  sous-commande `nowcast daemon`, que lance l'unité systemd. L'outil et le service
  sortent toujours à la même version : une seule chose à installer. Homebrew le place
  dans son répertoire `bin`, qui est dans le `PATH`. Depuis les sources, pour le
  développement, il s'installe dans `~/.local/bin` (`cargo install --root ~/.local`),
  d'ordinaire dans le `PATH`, contrairement à `~/.cargo/bin`. L'adaptateur Claude Code
  lance `nowcast` depuis le `PATH`.
- **Une commande installe le service : `nowcast setup`.** Elle écrit les deux unités
  systemd de l'utilisateur (`nowcast.socket`, `nowcast.service`) en fichiers ordinaires
  dans `$XDG_CONFIG_HOME/systemd/user/`, active le socket, puis active les briques
  natives choisies. Les unités viennent du binaire, qui les embarque : une seule voie
  pour Homebrew et pour les sources, alors qu'un binaire installé depuis les sources
  ne sait pas où est le dépôt. Le service tourne depuis le chemin du binaire, ou depuis
  le chemin `opt` de Homebrew quand le binaire est dans le Cellar, dont le prochain
  `brew upgrade` retire le chemin versionné.
  - **Relancée, elle répare et ne change rien d'autre.** Une unité absente est écrite,
    une unité qui diffère (après une mise à jour, ou un lien d'une installation à la
    main) est réécrite. C'est par là qu'une unité modifiée arrive chez l'utilisateur.
  - **`nowcast status` dit quand la relancer.** Le binaire installé compare les unités
    en place à celles qu'il écrirait : `setup` vaut `current`, `outdated` ou `missing`
    dans sa sortie `--json`, et une ligne le dit hors de `current`. L'adaptateur Claude
    Code le lit au début de chaque session et l'affiche dans un toast. Il n'y a donc
    rien à relancer après une mise à jour qui ne change pas les unités.
  - **Les briques se cochent dans une liste.** Dans un terminal, sans brique en
    argument, elle propose les briques natives, celles déjà actives cochées ; décocher
    en désactive une. Une brique cochée passe par sa configuration, comme avec
    `enable`, et une configuration en échec arrête `setup`, qui n'a pas de
    `--force`. Sans terminal (un script, une CI), seules les briques nommées en
    argument sont activées. Les briques externes s'installent de leur côté, par
    `nowcast bricks enable`.
  - **`nowcast setup --remove` défait la partie systemd**, avant `brew uninstall` :
    arrêt du socket et du service, retrait des unités et du lien d'activation. Les
    briques et leurs fichiers restent.
  - **Écarté : `brew services`.** Sous Linux, Homebrew ne génère qu'un `.service`
    lancé à l'ouverture de session, sans unité socket : le service tournerait en
    permanence au lieu de démarrer à la première connexion.
- **`nowcast reload` redémarre le service sur le binaire installé.** Après une mise à
  jour, le service en marche garde l'ancien binaire, et ne s'arrête pas seul tant
  qu'une session tient `watch`. `reload` lance `systemctl --user restart
  nowcast.service`, puis lit `GET /v1/service` et affiche la version d'avant et celle
  d'après (`0.1.0-alpha.5 → 0.1.0-alpha.6`) ; sous `--json`, `{"before": <version ou
  null>, "after": <version>}`. Il redémarre même à version égale : un binaire
  reconstruit depuis les sources garde la sienne.
  - **Un service qui ne répond plus est redémarré sans attendre.** Le service en
    marche a 1 s pour dire sa version : c'est précisément lui qu'un redémarrage
    répare. Sans réponse, la version d'avant est inconnue (`null`).
  - **Une erreur après le redémarrage le dit.** Si le nouveau service ne répond pas,
    le message d'erreur précise que systemd l'a redémarré, et quelle version tournait
    avant.
  - **Un service arrêté n'est pas réveillé.** Quand systemd tient le socket sans que
    le service tourne, la prochaine connexion lancera déjà le binaire installé :
    `reload` le dit et sort en 0, comme `status` ne se connecte pas dans ce cas.
    Sous `--json`, `before` et `after` valent alors `null` tous les deux.
  - **Il ne vaut que sous systemd, avec des unités à jour.** Sans les unités de
    `setup`, ou avec un socket donné explicitement, il n'y a rien à redémarrer pour
    lui : il le dit et sort en erreur. Des unités `outdated` le font refuser aussi, en
    renvoyant à `nowcast setup` puis `nowcast reload` : redémarrer d'abord ferait
    tourner le nouveau binaire sous les anciennes unités, et demanderait un second
    redémarrage.
  - **« Sans perte » couvre ce que les clients gardent.** Pendant le redémarrage,
    systemd garde le socket : une connexion attend le nouveau service au lieu
    d'échouer. Les clients refont le reste, comme après un arrêt à vide : le mod
    central déclare à nouveau la session sur le `428`, reprend ses abonnements et
    relance `watch` ; son état garde chaque dernière valeur jusqu'à ce que la brique
    réabonnée en publie une nouvelle. Sont perdus l'historique de chaque flux, que
    signale le `flow-gap` de la reprise (`03-contrats.md` section 3), et ce qu'une
    brique ne garde qu'en mémoire, qu'elle relit.
  - **Ce qui renvoie à `reload`.** `nowcast status`, quand la version en marche
    diffère de l'installée, et le mod central, quand il refuse un service trop
    ancien, nomment la commande plutôt qu'un redémarrage à faire soi-même.
    `status` ne la propose que là où elle aboutirait : unités à jour et socket de
    systemd. Avec des unités `outdated`, il dit `nowcast setup` puis `nowcast
    reload` ; sans unités ou sur un socket donné, il dit de redémarrer le service.
  - **Écartés pour l'instant**, faute d'un consommateur qui souffre de la perte de
    l'historique : un service qui écrit ses flux (dernières valeurs, historique) sur
    disque à l'arrêt et les relit au démarrage, à reprendre avec la trace des flux
    terminés (issue #58) si le besoin vient ; une passation du socket et de l'état
    d'un processus à l'autre, dont le seul gain sur le précédent est d'éviter une
    reconnexion que les clients font déjà.
- **Un adaptateur mince par agent, dans le dépôt de nowcast** (par exemple
  `clients/claude-code/`, plus tard `clients/codex/`). Il traduit les événements de
  l'agent (début de session, changement de session, fin) en requêtes au service, et
  s'appuie sur l'outil commun pour le reste. Un agent qui n'a que des hooks ponctuels
  s'en sert par `nowcast get`.
- **Pour Claude Code, l'adaptateur est le mod central de la session ; seul le flux est
  centralisé.** Le mod central lance `nowcast watch`, tient l'unique flux SSE de la
  session, déclare la session et ses changements (début, `/clear`, reprise), et écrit
  chaque flux reçu dans son état de plugin (`$.state`). Les requêtes (s'abonner, se
  désabonner, demander un rafraîchissement) partent directement du processus de
  l'agent vers le service en HTTP : tous les mods tournent dans le même processus
  d'ancrage, donc le service les rattache à la même session que le flux. Un mod qui
  s'abonne suit son abonnement dans l'état du mod central, qui lui donne le flux une
  fois connu (voir plus bas). Pas d'API de requêtes entre mods à concevoir. Validé par un spike, puis
  par l'implémentation (voir « Ce que peuvent les clients »).
- **Le mod central entre dans la conversation de la même façon à chaque changement.**
  La conversation est l'identifiant de session de Claude Code : `/clear` en crée un
  nouveau, `--resume`, `--continue` et `/resume` reviennent à celui de la conversation
  reprise (seul `--fork-session` en crée un). Au démarrage du processus, quand le
  moteur lie une autre conversation (`session.load` : `/clear`, reprise, branche), et
  en filet de sécurité au début d'un tour sous un autre identifiant, il y entre, dans
  cet ordre :
  1. il déclare la nouvelle session au service, une fois : `watch`, relancé ensuite,
     ne la déclare pas une seconde fois avant de se connecter ;
  2. il déplace les abonnements qui suivent la conversation. Une requête nomme le
     paramètre que le mod remplit avec l'identifiant
     (`subscribe({ name, brick: "claude-code", kind: "sessions", params: {},
     conversation: "id" })`). Il garde la requête telle quelle et, à chaque entrée,
     supprime l'abonnement à l'ancien identifiant avant d'en prendre un au nouveau,
     sous le même nom, avant toute autre écriture : la valeur de l'ancien flux ne
     revient plus au consommateur ;
  3. il réécrit les autres abonnements dans l'état, que le changement a vidé ;
  4. il publie la conversation dans son état (`conversation: { id, since }`) : un
     consommateur repart de zéro sur cette écriture, sans déduire le changement d'une
     fin de session ni attendre une minuterie ;
  5. il envoie aussitôt les mesures de la conversation (`05-brique-claude-code.md`) :
     une nouvelle conversation montre un contexte vide plutôt que celui de la
     précédente, une conversation reprise montre le sien ;
  6. il repart d'une liste de worktrees vide, abandonne les flux forge suivis pour
     ceux de la conversation quittée, et localise aussitôt le worktree actif.

  Un rechargement du mod n'est pas une entrée : il retrouve la conversation dans son
  état, qui survit au rechargement et pas au processus. Une compaction non plus (même
  conversation, le moteur mesure le nouveau contexte), ni un redémarrage du service
  (le mod déclare à nouveau la même session). Le service et les briques ne changent
  pas : la notion de conversation reste dans le client. Écartés : laisser chaque
  consommateur déduire le changement de `session.end` avec une minuterie, car aucun
  `session.start` ne suit un `/clear` ni un `/resume` ; et réabonner tous les
  abonnements à chaque changement, ce qui couperait ceux qui suivent le processus.
- **Le mod central publie chaque compaction de la conversation** dans son état
  (`compaction: { conversation, at }`), qu'un consommateur suit avec un hook
  `state.set`. Sur un compte d'organisation, un mod géré placé en tête
  (`cc-plugin-sec-default`) fait passer `session.compact` devant tous les mods
  utilisateur, ainsi que les lignes de la compaction dans `session.append` : le
  hook ne suffit pas. Le mod garde donc une ancre, la plus ancienne ligne de la
  conversation depuis laquelle une lecture par plage (`$.session.messages({ after
  })`, Claude Code 2.1.346 et plus) lit encore. Une compaction laisse cette ligne
  derrière elle et la lecture est refusée ; un rewind retire les lignes récentes et
  la garde, il n'est pas signalé. Un rewind jusqu'au tout début la retire aussi et
  compte comme une compaction : le contexte est alors vide.

  Le mod vérifie l'ancre quand un `session.measure` montre un contexte plus petit
  que le précédent, et ne paie donc la lecture qu'à ce moment-là. Limites acceptées :
  une compaction qui ne fait pas baisser le contexte (une conversation courte, dont
  le résumé pèse plus que l'échange) n'est vue qu'à une baisse ultérieure ; un
  résumé à partir d'un message choisi (« Summarize from here ») garde les premières
  lignes et passe inaperçu ; une compaction survenue avant que le mod ait trouvé
  son ancre (le moteur la refuse un instant) passe inaperçue elle aussi ; un moteur
  antérieur à 2.1.346 n'offre que le hook.
  Écartés : vérifier l'ancre au début et à la fin de chaque tour, plus sûr mais qui
  relit la conversation depuis la dernière compaction à chaque fois ; déduire la
  compaction d'une baisse du nombre de messages, qu'un rewind provoque aussi ; et
  `promptCache.recacheTokens`, jamais renseigné en 2.1.347.
- **Le mod central refuse un service trop ancien.** Il déclare la plus ancienne
  version du service qu'il accepte, et lit celle du service en marche
  (`GET /v1/service`, `03-contrats.md` section 3) avant tout autre échange avec
  lui : avant de déclarer la session, puis avant chaque lancement de `watch`. Un
  service antérieur à ce champ ne l'annonce pas : le mod lit alors celle de
  `nowcast --version`, le binaire installé. Plus ancienne, rien d'autre ne part
  vers le service : le flux reste arrêté (`stopped`), son erreur dit les deux
  versions, et chaque requête de `$.nowcast` répond `service_too_old`, un
  abonnement restant en attente (`retrying`). Le mod relit la version à chaque
  relance de `watch`, si bien qu'un redémarrage du service en cours de session est
  pris. Lire le binaire installé ne suffisait pas : après une mise à jour, le
  service déjà lancé garde l'ancien binaire jusqu'à son redémarrage, et ne s'arrête
  pas seul tant qu'une session le tient.
- **Le mod central envoie les mesures de sa session** à la brique claude-code, quand
  elle est activée : il s'abonne au flux de sa session, y envoie une entrée à l'entrée
  dans une conversation, après chaque requête au modèle et à chaque
  `session.measure`, et y relit ce que la brique
  en retient (`05-brique-claude-code.md`). Ce flux suit
  l'identifiant de session : à l'entrée dans une conversation, le mod s'abonne au
  nouveau sous le même nom, ce qui remplace l'abonnement à l'ancien.
- **L'affichage n'est jamais l'affaire du mod central.** Il porte la logique et sert
  d'interface entre le service et les mods d'affichage, qui montrent ce qu'il tient.
- **Le mod central rafraîchit la brique forge sur ce que fait son agent.** Il observe
  les appels d'outils de son agent : `git push`, `gh pr|issue|run|workflow|api`,
  `az repos|boards|pipelines`, les appels REST (`curl` vers l'API d'une forge) et
  les outils des serveurs MCP GitHub et Azure DevOps. Il fait de chacun une portée
  (`{remote, types, number}`), le dépôt tiré des arguments (`-R`, l'URL que `gh`
  affiche, le chemin de l'API, les paramètres MCP) ou à défaut du répertoire de
  travail, et demande le rafraîchissement de cette portée (`06-brique-forge.md`, « Ce
  que reconnaît le client »). Quand le dépôt reste introuvable, il demande celui de
  tous les flux de la sorte. Une session qui agit sur un autre dépôt rafraîchit ainsi
  ce que suit une autre session, sans connaître ses flux. Reconnaître ces appels est
  propre à l'agent, donc au client, pas à la brique. Un service trop ancien pour
  les portées reçoit la demande par sorte : elles ne font pas relever la plus
  ancienne version du service que le mod accepte.
- **Un mod d'affichage demande un rafraîchissement dans les mêmes termes neutres**,
  par le mod central, sans parler la langue du service :
  `$.nowcast.refreshForge({remote?, cwd?, types?, number?})`. `cwd` désigne le
  dépôt par son remote de push, relatif au répertoire de la session, celui-ci par
  défaut ; `remote` prime sur lui. La demande passe dans la même file que celles de
  l'observation, avec les mêmes replis (par sorte quand le dépôt reste introuvable
  ou que le service refuse la portée), et rend l'échec s'il y en a un.
- **Le mod central traduit chaque worktree de sa session en clés forge** : la branche
  où `git push` l'enverrait, et l'URL de ce remote, ni l'amont ni le seul `origin`.
  Il la lit dans `@{push}` (`git rev-parse --abbrev-ref --symbolic-full-name @{push}`
  donne `<remote>/<branche>`). Quand git ne le résout pas, la clé est le nom local sur
  le remote de push : `branch.<nom>.pushRemote`, sinon `remote.pushDefault`, sinon le
  remote de l'amont, sinon `origin`. Une branche pas encore poussée a donc sa clé, et
  son flux montre `head_sha: null`. La clé est rangée dans l'entrée du worktree
  (`05-brique-claude-code.md`, « La liste »).

  Vérifié le 2026-11-13 (git 2.56) : `git switch -c <branche> origin/main` donne
  `origin/main` pour amont jusqu'au premier `git push -u`, d'où l'abandon de l'amont.
  Avant ce push, `@{push}` échoue avec `push.default` à `simple` (le défaut, où `git
  push` refuse aussi) comme à `current` (tant que `refs/remotes/origin/<branche>`
  n'existe pas) : le repli donne `origin/<branche>`. Après, il donne
  `origin/<branche>` dans les deux cas. À `upstream`, il donne `origin/main`, là où
  `git push` enverrait vraiment.

  Brique forge activée, il s'abonne aux flux `pr` et `pipelines` de ces clés, dans
  ses propres abonnements, sous les noms `worktree-pr:<path>` et
  `worktree-pipelines:<path>` : un mod d'affichage trouve les flux d'un worktree
  par ces noms. Il s'abonne à nouveau quand la clé change, retire les abonnements
  d'un worktree sorti de la liste, et tous après un `/clear` ou une reprise. Une
  clé que la brique refuse (`subscription_refused`, un remote qu'aucun provider ne
  reconnaît) n'est plus demandée tant qu'elle ne change pas. Une réponse
  `unknown_brick` arrête jusqu'à la session suivante ce qui l'a reçue : les
  abonnements des worktrees, ou les rafraîchissements (observation et
  `refreshForge`). Il voit un `git switch` lancé par son agent
  (`05-brique-claude-code.md`, « Du fichier au worktree »), pas un lancé dans un
  terminal, jusqu'à ce que la brique git (#51) lui donne l'état local.
- **Le mod central relève les worktrees où travaille sa session**, d'après les
  appels d'outils et son répertoire, marque celui où elle se trouve, et les tient
  dans son état, brique claude-code activée ou non. Une session peut travailler
  dans un autre worktree que le sien : un consommateur qui ne suivrait que son
  répertoire montrerait la mauvaise branche. Lire ces appels est
  propre à l'agent, donc au client ; choisir quels worktrees montrer revient au
  consommateur (`05-brique-claude-code.md`, « Les worktrees de la session »).
- **Ce que coûte la session à la machine se lit dans la brique system**, sans rien
  de propre à Claude Code. Un mod s'abonne à sa sorte `process` avec une clé vide
  (`$.nowcast.subscribe({ name, brick: "system", kind: "process", params: {} })`) :
  ses requêtes partent du processus de l'agent, qui est son ancrage, et le service
  passe ce pid à la brique (`03-contrats.md`, « L'ancrage de l'abonné »). Il reçoit
  la mémoire et le CPU de Claude Code et de tout ce qu'il a lancé
  (`07-brique-system.md`). Le mod central n'a rien à faire pour cela.
- **Une brique reste facultative pour le mod central.** Ce qu'il fait pour une
  brique ne vise que ses flux, ou ne part qu'une fois la brique activée (la réponse
  `unknown_brick` dit qu'elle ne l'est pas). Sans la brique, il ne fait rien pour
  elle, sans erreur ni attente.
- **Un `watch` par identifiant de session.** Comme `/clear` vide l'état du plugin, le
  mod central arrête alors `watch` et le relance sous le nouvel identifiant, sans
  `Last-Event-ID` : le service envoie à nouveau chaque dernière valeur, qui remplit
  l'état vidé. Il ne se réabonne pas : les abonnements suivent l'ancrage, sauf ceux
  qui suivent la conversation, déplacés avant le nouveau `watch`, qui n'envoie donc
  plus l'ancien flux.
- **La bibliothèque des mods est `$.nowcast`, un *noun* de l'API plugin ajouté par le
  mod central.** Un mod qui déclare `nowcast` dans ses dépendances reçoit
  `subscribe`, `unsubscribe`, `refresh`, `refreshBrick`, `refreshForge`, `closeWorktree`, `input`, `last` et `history`, typés par le contrat du mod
  central. `history` lit l'historique d'un flux après un identifiant
  (`GET /v1/flows/{flow}?after=<id>`) : c'est ainsi qu'un mod qui s'abonne en cours de
  session à un flux déjà suivi lit ce qui a précédé. L'état partagé, lui, ne garde que
  la dernière valeur de chaque flux et ne note pas les `flow-gap`. Chaque appel rend un
  résultat (succès, ou statut et code d'erreur), jamais une exception. Les requêtes
  partent toujours du processus de l'agent, directement vers le service. Écartés :
  - un fichier que chaque mod copie : un mod n'importe que des fichiers de son propre
    dossier, et le moteur refuse un module qui passe `$` à une fonction qu'il ne peut
    pas suivre ;
  - un plugin séparé qui ajouterait le nom : à côté du flux, la bibliothèque écrit la
    dernière valeur rendue par un abonnement dans l'état partagé, visible de tous les
    lecteurs, et sait quand le flux revient pour vérifier ses abonnements et se
    réabonner à ceux que le service a perdus. Un mod qui lit des flux dépend déjà du
    mod central.

  En contrepartie, le code de la bibliothèque évolue avec le mod central, un mod
  chargé sans lui n'a pas `$.nowcast`, et tout plugin peut observer ou réécrire les
  appels, qui sont des événements du moteur.
- **Le mod central garde chaque abonnement, sous un nom que choisit le mod qui le
  prend.** Un consommateur demande un flux et lit ses mises à jour, rien de plus : il
  ne retente rien, ne trie pas les valeurs périmées et n'appelle pas le service.
  - **Un abonnement porte un nom**, unique dans le mod qui le prend :
    `subscribe({ name, brick, kind, params })`. Le mod central le range sous
    `<mod>/<nom>`. Le mod vient de `next.origin`, que le moteur fixe et qu'aucun mod
    ne peut falsifier : deux mods ne se gênent pas. Le même nom avec la même requête
    rend l'abonnement en place ; avec une autre requête, il le remplace, si bien
    qu'un changement de branche n'a rien à désabonner. `unsubscribe({ name })` le
    retire. Une suppression que le service n'a pas reçue (service absent) est
    gardée et refaite à chaque reconnexion du flux : le mod répond quand même
    `ok`, la fin de l'abonnement est à sa charge.
  - **Un abonnement vit jusqu'à `unsubscribe`**, que sa première tentative ait réussi
    ou non. Seule une requête qui ne peut jamais aboutir est refusée, sans rien
    garder : `unknown_brick`, `unknown_kind`, `invalid_params`, `invalid_request` (un
    corps mal formé). Une brique non activée
    répond `unknown_brick`, et le service ne peut pas la distinguer d'un nom mal
    tapé : il faut l'activer, puis recharger le mod. Toute autre erreur (service
    absent, `brick_unavailable`, `subscription_refused`, `5xx`) est retentée après
    1 s, délai doublé jusqu'à 60 s, et aussitôt à chaque reconnexion du flux.
  - **Le mod central refait ce que le service a perdu** : après un redémarrage du
    service, une brique retirée ou abandonnée après ses relances. Il le vérifie à
    chaque reconnexion du flux, et quand le flux d'un abonnement se termine ou tombe
    en erreur. Un abonnement resté actif au moins une minute est repris aussitôt ;
    perdu plus tôt, il l'est après le délai des tentatives, doublé à chaque perte.
    Sans cela, une brique que le service abandonne après ses relances serait
    relancée aussitôt, sans fin. Une erreur définitive à ce moment laisse
    l'abonnement en échec, avec sa raison, sans nouvelle tentative de lui-même. Un
    `subscribe` du même nom et de la même requête le tente à nouveau : un
    consommateur rechargé après la réactivation de sa brique le retrouve ainsi.
  - **L'état dit où en est chaque abonnement** : une famille `subscriptions`, indexée
    par `<mod>/<nom>`, avec son statut (`active`, `retrying` ou `failed`), la raison
    d'un échec et son flux une fois connu. L'identifiant étant déterministe, un
    consommateur suit son abonnement sans attendre la réponse, puis lit la valeur
    dans `flows`. Un nouvel abonnement efface la valeur `ended` qu'un ancien a
    laissée sur son flux.
  - **Ni un `/clear` ni un rechargement ne coupent un abonnement**, sauf un
    abonnement qui suit la conversation, que l'entrée déplace. La famille sert
    aussi de registre au mod central : elle survit à son propre rechargement, et il
    la réécrit depuis sa mémoire après un `/clear`, qui la vide. Comme l'API plugin
    ne liste pas les membres d'une famille, une clé `subscribed` de son état donne
    les identifiants gardés, qu'il relit après un rechargement. Un consommateur
    rechargé s'abonne à nouveau sous les mêmes noms et retrouve ses abonnements. Un
    nom qu'il n'utilise plus reste abonné jusqu'à la fin du processus : le mod
    central ne voit pas le rechargement d'un autre mod (voir « Ce que peuvent les
    clients »). Un identifiant de chargement dans `next.origin`, si le moteur en
    donne un, suffirait à retirer ces restes.

  Écartés :
  - un abonnement par appel, sans nom : chaque rechargement d'un consommateur laisse
    les siens orphelins jusqu'à la fin du processus ;
  - un identifiant de chargement généré par chaque consommateur : il n'aide pas au
    changement de branche, et deux modules d'un même plugin s'effaceraient l'un
    l'autre ;
  - un abonnement partagé par requête identique : celui d'une requête changée pendant
    un rechargement reste orphelin.
- **Aucun mécanisme interne non documenté d'un agent** (variable d'environnement,
  fichier de session) n'entre dans le modèle : seules les API publiques des agents
  comptent. Une exception, dans l'adaptateur Claude Code et pour une mesure
  seulement : le mod central lit les transcriptions de la session au chargement,
  pour retrouver les tokens consommés avant lui et l'état du cache, qu'aucune API ne
  donne alors (`05-brique-claude-code.md`). Illisibles, il compte depuis son
  chargement et la brique suppose une heure.

## Ce que peuvent les clients

- **Plugin Claude Code.** Vérifié dans les types de son API plugin (version 2.1.318).
  - Le code des plugins tourne dans le processus de l'agent : un `$.http.fetch` part de
    ce processus, un sous-processus lancé par `$.process.spawn` en est un enfant
    direct. Les deux remontent au même ancrage.
  - `$.http.fetch` sait passer par un socket Unix (`socketPath`) mais ne rend la
    réponse qu'une fois complète ; il ne lit pas un flux.
  - `$.process.spawn` lit la sortie d'un processus au fil de l'eau, mais n'écrit sur
    son entrée qu'une fois, puis la ferme. Les commandes passent donc par HTTP, pas
    par l'outil lancé.
  - Tout arrive en texte, jamais en octets bruts : un protocole binaire n'atteint pas
    ce client directement.
  - `$.session.id()` donne l'identifiant de session ; l'événement de fin de session
    porte sa raison, dont `clear`. Après un `/clear`, aucun événement de début n'est
    émis. Observé sur 2.1.319 : un `/clear` se présente comme une fin de session de
    raison `clear`, et le nouvel identifiant apparaît dans `$.session.id()` peu après.
    Observé le 2026-11-26 : un `/resume` en cours de session se présente de même, en
    raison `resume`, sans `session.start` non plus. Avant la première requête,
    `$.session.usage().context` ne donne que la fenêtre d'une nouvelle conversation
    (démarrage, `/clear`), et le contexte de la conversation reprise après
    `--resume` ou `/resume`.
  - Depuis 2.1.333, `session.load` signale chaque changement de conversation du
    processus (`/clear`, reprise, branche, retour en arrière), et son `next(e)` rend
    le nouvel identifiant une fois lié. Le kit de test ne peut pas le déclencher : seul
    le moteur répond `{ id }`. Un `/clear` dans une session `claude -p` le déclenche
    sans compte ni requête au modèle (observé sur 2.1.347). Le mod exige cette
    version (`engines` de son manifeste) : une plus ancienne refuse son module.
  - Le contexte, le cache, le modèle et l'effort d'une session n'existent que dans le
    moteur, qui les donne aux plugins par ses événements : le service ne peut pas les
    lire lui-même, le client les lui transmet.
  - Tout plugin lit l'état (`$.state`) de n'importe quel autre ; seul le propriétaire
    l'écrit, et une écriture est un événement qu'on peut intercepter.
  - L'état d'un plugin appartient à la session : `/clear` le vide. Observé sur
    2.1.319 : une valeur posée avant un `/clear` se relit en version 0 après.
  - Les `$.state.get` d'un même traitement d'événement lisent tous le même instant
    (documentation de l'API) : une boucle longue qui relit l'état voit des valeurs
    figées.

  Spike du 2026-11-05 (Claude Code 2.1.318, session sans interface `claude -p`, deux
  mods de test), les trois points sont validés :
  - Un mod suit les écritures d'un autre mod dans son état par un hook `state.set` et
    relit la valeur. Le sens inverse marche aussi : un mod écrit le flux qu'il veut
    dans son propre état, le mod central intercepte l'écriture. Écrire dans l'état
    d'un autre mod est refusé.
  - Un `$.http.fetch` par `socketPath` arrive avec le processus `claude` lui-même pour
    pair ; un `curl` lancé par `$.process.spawn` a `claude` pour parent direct. Même
    ancrage pour les requêtes et le flux.
  - Un `curl -N` lancé par un mod livre les événements SSE un par un, 0,1 à 3,3 ms
    après leur émission, sans regroupement.

  Contraintes à respecter dans la conception :
  - Le hook `state.set` d'un observateur s'exécute de façon synchrone, imbriqué dans
    l'écriture du propriétaire : un observateur lent ralentit le mod central, et un
    observateur peut réécrire ou refuser la valeur. Les hooks des mods restent donc
    minimaux. C'est une question de robustesse, pas de sécurité : tous les mods
    partagent déjà le même processus.
  - Hors rendu d'interface, ce hook est le seul moyen de suivre l'état d'un autre mod.
  - Une référence à l'état d'un autre mod (`{plugin, key}`) doit être un littéral.

  Revérifié avec l'implémentation (Claude Code 2.1.319, `claude -p`, vrai service,
  brique de test, mod central, mod d'exemple et mod observateur) : un mod
  s'abonne par `$.nowcast` et demande un rafraîchissement, la mise à jour lui arrive
  par le flux du mod central, ce qui n'est possible que si requête et flux partagent
  un ancrage ; après un `/clear`, le nouvel identifiant est déclaré et la dernière
  valeur réécrite dans l'état vidé, sans nouvel abonnement.

  Spike du 2026-11-08 (Claude Code 2.1.319, `claude -p`, deux mods de test, l'un
  dépendant de l'autre, rechargés à chaud par `CLAUDE_CODE_PLUGIN_DIR_WATCH`) :
  - Le hook d'un *noun* reçoit le mod appelant dans `next.origin` (`{ plugin, tier }`),
    identique avant et après un rechargement de ce mod : rien ne distingue deux
    chargements.
  - L'état d'un mod survit à son rechargement : une valeur posée avant se relit en
    version 1.
  - Un mod ne voit pas le rechargement d'un mod qui dépend de lui : `plugin.register`
    n'est jugé que par les mods chargés avant, et le moteur charge un mod avant ses
    dépendances. Aucun autre événement ne le signale.

  Non vérifié : une session interactive (comportement attendu identique), plusieurs
  observateurs sur la même clé, et le rechargement à chaud du mod central.
- **Codex et Droid.** Leurs hooks sont des commandes ponctuelles, lancées sur des
  événements de session ; ils lisent à un instant donné, pas en continu. Les hooks
  descendent du processus de l'agent, donc l'identité du noyau les rattache à leur
  session.

## Pourquoi SSE

C'est le seul candidat qu'un plugin Claude Code consomme sans rien installer, et un
hook ponctuel s'en sert avec un simple `curl`. `Last-Event-ID` correspond au numéro de
séquence de l'enveloppe, ce qui permet de reprendre un flux après une coupure. HTTP
permettra plus tard de négocier un autre encodage par `Accept` sans rien casser.

| Candidat | Plugin Claude Code | Bidirectionnel | Verdict |
|---|---|---|---|
| SSE + HTTP sur socket Unix | `fetch` pour les requêtes, un processus lancé pour le flux | flux descendant + appels séparés | retenu |
| Varlink (réponses en flux) | tout passe par `varlinkctl` | non : un appel en flux occupe la connexion | second choix |
| JSON-RPC ou lignes JSON sur socket brut | via `nc -U`, selon la variante installée | oui | possible, découpage maison |
| MessagePack-RPC | inutilisable : tout arrive en texte | oui | réservé aux clients compilés |
| WebSocket sur socket Unix | pas d'upgrade dans `fetch` | oui | n'apporte rien sans navigateur |
| gRPC en flux | non (HTTP/2) | oui | écarté |
| D-Bus | via `busctl` | oui | écarté : bus partagé, contraire au socket privé |

Mesure du 2026-11-04 (serveurs de test mono-thread) : 5 000 événements SSE d'environ
750 octets reçus par `curl -N` en 17 ms, contre 66 ms par `varlinkctl`. Pour une
requête ponctuelle, c'est le lancement du processus client qui domine, pas le
protocole.

## À trancher

- **Vérifier en session interactive `/clear` et plusieurs observateurs sur la même
  clé.** Le rechargement à chaud et le rafraîchissement y ont été vérifiés (Claude Code
  2.1.319) ; `/clear` seulement en session sans interface (`claude -p`).

## Hors périmètre pour l'instant

- **Les tableaux de bord dans un navigateur.** Pas un besoin aujourd'hui, gardé en tête :
  ce qui compte, c'est que Claude Code ne sera pas le seul client. Une page web ne peut
  pas joindre un socket Unix ; sans port TCP, deux voies existeraient : une extension de
  navigateur avec native messaging, ou un tableau de bord natif qui ouvre le socket.

## Sources

- https://learn.chatgpt.com/docs/hooks
- https://docs.factory.com/reference/hooks-reference.md
- https://varlink.org/Method-Call
- https://developer.chrome.com/docs/extensions/develop/concepts/native-messaging
- https://github.com/cloudevents/spec/blob/main/cloudevents/formats/json-format.md
- https://lwn.net/Articles/992991 (`PIDFD_GET_INFO`)
