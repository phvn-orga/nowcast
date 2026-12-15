# La brique claude-code

État au 2026-11-07 : implémentation dans #62. Première brique native du dépôt, construite
sur les briques natives et l'entrée d'un flux (`01-briques.md`, `03-contrats.md`).

Elle publie ce qui appartient au compte Claude Code et à ses sessions. Chaque
consommateur lit une seule copie, tenue à jour, au lieu que chaque session lise la
sienne. Aujourd'hui, le quota d'une session ne bouge que lorsqu'elle envoie une
requête, alors que d'autres sessions, l'application de bureau ou claude.ai consomment
le même.

## Ce qu'elle publie

| Sorte | Clé | Flux | Publie | Accepte en entrée |
|---|---|---|---|---|
| `quotas` | aucune | `claude-code/quotas` | `claude-code.quotas/v1` | rien |
| `session` | `{"id": "<identifiant de session>"}` | `claude-code/session/<id>` | `claude-code.session/v1` | `claude-code.measure/v1` |
| `sessions` | `{}` | `claude-code/sessions` | `claude-code.sessions/v1` | rien |
| `sessions` | `{"id": "<identifiant de session>"}` | `claude-code/sessions/<id>` | `claude-code.session/v1` | rien |

- **`session` est le flux d'émission d'une session**, qui ne prend qu'un abonné :
  le premier. Elle y envoie ses mesures et y relit aussitôt ce que la brique en
  retient. Le `release` de ce flux dit à la brique que la session s'est arrêtée :
  désabonnement, `/clear`, ou mort de son processus.
- **Un second abonné est refusé** : tant que le flux vit, la brique répond au
  `subscribe` par l'erreur `taken`, que le client reçoit en `422`
  `subscription_refused`. Le service n'envoyant `release` qu'au départ du dernier
  abonné, un second abonné cacherait la fin de la session, et pourrait envoyer des
  mesures en son nom. Si un autre processus prend le flux avant la session, c'est
  elle qui est refusée et ses mesures ne partent pas.
- **`sessions` est la lecture**, de toutes les sessions ou d'une seule, par
  n'importe quel client : une autre session, un tableau de bord.

## Quotas

### Deux sources

- **L'API d'usage du compte.** `GET /api/oauth/usage`, l'adresse que lit `/usage`
  dans Claude Code (vu dans la version 2.1.319), avec le jeton OAuth que Claude Code
  garde dans `~/.claude/.credentials.json`. La réponse porte `five_hour` et
  `seven_day`, chacun avec `utilization` et `resets_at`, et des fenêtres
  hebdomadaires par modèle. Elle couvre tout ce que consomme le compte : claude.ai,
  l'application de bureau, les autres machines.
- **Les mesures des sessions.** L'événement `session.measure` de l'API plugin
  (2.1.319) porte les fenêtres que la dernière réponse de l'API a annoncées
  (`five_hour`, `seven_day`, avec `percentUsed` et `resetsAt`). Chaque session les
  envoie avec ses mesures (plus bas). Cette source est fraîche à chaque tour et ne
  dépend pas du jeton, mais elle ne voit pas les fenêtres par modèle.

S'y ajoute la copie que Claude Code garde de la réponse de l'API d'usage, dans
`~/.claude.json` (`cachedUsageUtilization`). Il ne l'écrit que quand il lit l'API
lui-même (sur `/usage`), mais elle est datée (`fetchedAtMs`) : la brique la prend
quand elle est plus récente que sa propre dernière lecture. Elle ne la relit que
tant que l'API d'usage n'est pas `ok` (avant la première lecture, jeton expiré,
attente après un `429`), et seulement quand le fichier a changé : il porte tous les
réglages de Claude Code.

Pour chaque fenêtre, la brique publie la lecture la plus récente de ces sources, avec
son instant et sa source. Elle publie quand un pourcentage, une échéance, une source
ou l'état de l'API change ; un `as_of` plus récent seul attend la publication
suivante, pour qu'un tour de session ne republie pas les quotas à chaque fois.

### Interrogation de l'API d'usage

- Seulement tant que le flux `quotas` a un abonné.
- Environ toutes les 60 s, et jamais deux fois en moins de 15 s. Claude Code
  s'attend à des réponses `429` sur cette adresse : sur un `429`, la brique respecte
  `Retry-After` quand il est présent, sinon double son intervalle jusqu'à 10 min, et
  revient à 60 s après une réponse réussie.
- Un `refresh` du flux `quotas` déclenche une lecture dès que ce rythme le permet.
  Des demandes rapprochées n'en font qu'une.
- Une API injoignable (réseau) laisse l'état tel quel : ce n'est pas un verdict sur
  la source, la lecture suivante vient à son tour.
- Les sessions n'ont pas à demander de rafraîchissement en fin de tour : leurs
  mesures portent déjà les fenêtres que leur dernière réponse a fait bouger.

### Le jeton

- La brique relit le fichier de Claude Code à chaque interrogation, puisque Claude
  Code le réécrit quand il renouvelle le jeton. Elle ne le renouvelle jamais
  elle-même : ce serait écrire dans le fichier d'un autre programme.
- Jeton expiré (date d'expiration passée, ou réponse `401`) : la brique n'interroge
  plus l'API, relit le fichier à chaque échéance et dès qu'il change (inotify), et
  reprend avec le jeton renouvelé. Les
  fenêtres continuent de vivre par les mesures des sessions. Comme Claude Code
  renouvelle son jeton quand il travaille, un jeton expiré signifie en pratique
  qu'aucune session Claude Code n'a tourné récemment sur la machine.
- L'état de cette source est publié dans le détail, à côté des fenêtres (plus bas).
  Ce n'est pas un `flow-error` : le flux reste servi, une de ses sources est à l'arrêt.

### `claude-code.quotas/v1`

```json
{
  "windows": [
    { "name": "five_hour", "percent": 23.5, "resets_at": "2026-11-07T18:00:00Z",
      "as_of": "2026-11-07T15:31:12Z", "source": "session" },
    { "name": "seven_day", "percent": 61, "resets_at": "2026-11-10T08:00:00Z",
      "as_of": "2026-11-07T15:30:40Z", "source": "usage-api" }
  ],
  "usage_api": { "status": "ok", "as_of": "2026-11-07T15:30:40Z" }
}
```

- `windows` : une entrée par fenêtre connue, sous le nom que lui donne sa source.
  `percent` va de 0 à 100. `source` vaut `usage-api` (lecture de la brique ou copie
  de Claude Code) ou `session`.
- `usage_api.status` : `pending` (pas encore lue), `ok`, `token_expired`,
  `no_credentials` (pas de fichier),
  `rate_limited` (en attente après un `429`) ou `unreadable` (réponse ou fichier dans
  un format inattendu). `as_of` date la dernière lecture réussie.

## Mesures des sessions

### Ce qu'une session envoie

Le mod central de Claude Code (`02-clients.md`), dans chaque session :

1. à son entrée dans une conversation (démarrage, `/clear`, reprise, `02-clients.md`),
   s'abonne à `session` avec l'identifiant de la conversation, et y envoie aussitôt
   ses premières mesures : une nouvelle conversation montre sa fenêtre de contexte
   vide au lieu du contexte de la précédente, une conversation reprise le sien dès
   l'entrée ;
2. envoie une entrée `claude-code.measure/v1` sur ce flux
   (`POST /v1/flows/{flow}/input`, `03-contrats.md`) après chaque requête au modèle
   et à chaque `session.measure`, en regroupant les envois rapprochés ;
3. à l'entrée dans une autre conversation, se désabonne du flux de l'ancien
   identifiant et s'abonne à celui du nouveau.

Un rechargement du mod n'est pas une entrée : il n'envoie rien avant la mesure
suivante.

Si la brique n'est pas activée, l'abonnement répond `404` `unknown_brick` : le mod
n'envoie rien pour cette session.

### `claude-code.measure/v1` (entrée)

```json
{
  "root": "/chemin/du/projet",
  "model": "claude-opus-5-5",
  "effort": "high",
  "context": { "tokens": 152340, "window": 200000, "percent": 76 },
  "tokens": { "input": 41210, "output": 88400, "cache_creation": 310500, "cache_read": 9120400 },
  "side_tokens": { "input": 120, "output": 40, "cache_creation": 2100, "cache_read": 610000 },
  "side_since": "2026-11-07T14:02:51Z",
  "last_request_at": "2026-11-07T15:31:10Z",
  "cache_ttl": "1h",
  "rate_limits": [
    { "name": "five_hour", "percent": 23.5, "resets_at": "2026-11-07T18:00:00Z" }
  ],
  "cost_usd": 4.12
}
```

| Champ | Ce que c'est | Source dans l'API plugin (2.1.319) |
|---|---|---|
| `root` | Répertoire de la session | `$.session.root()` |
| `model` | Modèle du fil principal | `$.session.model()` |
| `effort` | Effort de la dernière requête du fil principal | `turn.step`, champ `effort` ; facultatif |
| `context` | Remplissage de la fenêtre de contexte | `$.session.usage()` à l'entrée, puis `session.measure`, champ `context` |
| `tokens` | Tokens que le mod compte, par catégorie : les transcriptions, plus ce qu'il a vu depuis son chargement | transcriptions, puis somme des `usage` de `turn.step`, `model.fork`, `model.complete` et `session.compact` |
| `side_tokens` | La part de `tokens` que les transcriptions ne gardent pas, comptée depuis le chargement du mod | somme des `usage` de `model.fork`, `model.complete` et `session.compact` |
| `side_since` | Instant du chargement du mod, qui date ce comptage | horloge du mod |
| `last_request_at` | Instant de la dernière requête qui a lu ou écrit le cache du fil principal | transcription au chargement, puis `turn.step`, `model.fork` (plus bas) |
| `cache_ttl` | Durée de vie du cache du fil principal, `5m` ou `1h` ; facultatif | transcription au chargement, puis `session.measure`, champ `promptCache.ttl` |
| `rate_limits` | Fenêtres de quota de la dernière réponse ; vide hors abonnement | `session.measure`, champ `rateLimits` |
| `cost_usd` | Coût de la session ; facultatif | `session.measure`, champ `cost.usd` |
| `worktrees` | Worktrees où la session est passée, le plus récent d'abord, celui de son répertoire marqué, ceux où elle a écrit distingués ; facultatif | `tool.call` (« Les worktrees de la session ») |
| `agents` | Sous-agents et teammates de la session, tels que le moteur les liste, avec ce que le mod a vu de leurs requêtes ; facultatif | `$.agent.list()`, `turn.step`, `turn.complete` (« Les agents de la session ») |

`context` et `tokens` ne mesurent pas la même chose. `context` est ce que la prochaine
requête du fil principal renverra au modèle. `tokens` est tout ce que la session a
consommé avec ses identifiants, lectures du cache comprises, celles-ci à part. Le mod
prend l'`usage` de chaque requête (`input_tokens`, `output_tokens`,
`cache_creation_input_tokens`, `cache_read_input_tokens`) là où l'API plugin le rend :

- `turn.step`, pour chaque requête du fil principal et de ses sous-agents (`agentId`
  distingue un sous-agent) ;
- `model.fork` et `model.complete`, pour les requêtes qu'un mod envoie lui-même. Le
  hook du mod voit celles des autres mods ;
- `session.compact`, pour la requête du résumé quand le moteur compacte lui-même.

Le mod tient la somme et envoie des totaux, pas des écarts : une entrée perdue ne
fausse pas la suivante. Trois dépenses restent hors du compte, faute d'`usage` dans
l'API plugin : `$.model.classify`, dont le résultat n'est qu'une étiquette ; les
autres requêtes annexes du moteur s'il en fait (titre de session par exemple) ; et,
sur un compte d'organisation, le résumé d'une compaction, car `session.compact` n'y
atteint pas le mod (`02-clients.md`) et rien d'autre ne donne son `usage`.
`cost_usd` en inclut le prix.

`last_request_at` suit le vrai cache du fil principal : une requête le déplace si sa
réponse a lu ou écrit un cache, et si elle commence comme la dernière requête du fil
principal. Une requête qui n'a pas reçu de réponse n'a rien rafraîchi. Le fil
principal remplit la seconde condition. Un fork la remplit aussi quand il tourne à
l'effort du fil principal (aucun nommé, ou le même) : il relit son entrée de cache, ou
la recrée si elle a expiré. Le keep-warm d'un mod est ce cas. Un fork à un autre effort
peut avoir écrit une entrée à lui sans toucher celle du fil principal, quand le modèle
prend l'effort pour toute la requête et non par message. Ni son résultat ni son `usage`
ne disent lequel des deux s'est produit : il laisse l'heure telle quelle, quitte à
montrer une échéance plus proche que la vraie. Un fork termine parfois après un tour
qui a commencé après lui : l'heure ne fait qu'avancer.

**Au chargement du mod**, une session peut avoir déjà tourné : une reprise, ou un
rechargement du plugin en cours de session. Les requêtes d'avant n'ont déclenché aucun
`turn.step` chez lui. Le mod part alors des transcriptions de la session et de ses
sous-agents, là où le moteur les place (`$.session.info().transcriptPath`, et
`<id>/subagents/*.jsonl` à côté), lues par `$.fs` par morceaux de 4 Mio : il y
somme l'`usage` de chaque réponse, une fois par identifiant de message. Dans celle du
fil principal, la dernière réponse qui a lu ou écrit le cache donne
`last_request_at` : la date de la ligne qui précède son premier enregistrement (le
prompt ou les résultats d'outils auxquels elle répond), que la requête suit aussitôt.
Une réponse s'écrit en un enregistrement par bloc de contenu, et le premier arrive
après la réflexion du modèle : sa date avancerait l'échéance du cache d'autant. La
dernière réponse qui a écrit en cache donne `cache_ttl`. Il ajoute ensuite chaque requête qu'il voit, et
une requête vue depuis l'emporte sur la transcription. Une transcription illisible ou dans un format inattendu le fait
compter depuis son chargement, sans erreur. Après un `/clear`, la nouvelle session a
une transcription vide et repart de zéro.

Les forks, les completions et les résumés de compaction ne sont pas écrits dans les
transcriptions : un mod rechargé ne les retrouve pas. Il les compte donc aussi à part,
dans `side_tokens`, depuis son chargement, que `side_since` date. La brique fait le
reste. Elle garde sur disque la somme des comptages des chargements précédents
(plus bas). Quand une mesure arrive avec un `side_since` plus récent que celui qu'elle
connaît, elle y ajoute le dernier `side_tokens` du chargement précédent. Elle publie
`tokens` et `side_tokens` augmentés de cette somme : le total ne recule ni après un
rechargement du mod, ni après une reprise, ni après un redémarrage de la machine. Une
mesure dont le `side_since` est plus ancien que celui que la brique connaît vient d'un
chargement déjà remplacé : ses tokens sont ignorés.

Le mod n'a ainsi rien à relire. La réponse à un abonnement ne lui rendrait pas la
valeur gardée : le service la construit quand la brique confirme l'abonnement, avant
la publication qui suit.

**Après chaque tour**, `session.measure` donne `cache_ttl` (`promptCache.ttl`). Le
moteur ne le connaît pas après une reprise tant qu'aucune requête n'est partie
(observé sur 2.1.347) : la transcription le donne d'ici là. `last_request_at` garde
la règle ci-dessus, même si le moteur fait avancer l'échéance de son propre cache
(`promptCache.expiresAt`) après un fork à un autre effort (observé sur 2.1.347).

Ce sont les seules lectures d'un mécanisme interne de Claude Code, faute d'API
publique qui donne les tokens d'avant le chargement et l'heure de la dernière requête
qui a touché le cache (voir `02-clients.md`). Tout le reste vient des API publiques du
moteur. `~/.claude/sessions/*.json` reste écarté, et le contexte vient du moteur, pas
d'un calcul sur la transcription.

### `claude-code.session/v1` et `claude-code.sessions/v1`

Une session, telle que la brique la retient :

```json
{
  "session": "4f1c…",
  "updated_at": "2026-11-07T15:31:12Z",
  "ended_at": null,
  "root": "/chemin/du/projet",
  "model": "claude-opus-5-5",
  "effort": "high",
  "context": { "tokens": 152340, "window": 200000, "percent": 76 },
  "tokens": { "input": 41210, "output": 88400, "cache_creation": 310500, "cache_read": 9120400 },
  "side_tokens": { "input": 360, "output": 95, "cache_creation": 2100, "cache_read": 1840000 },
  "last_request_at": "2026-11-07T15:31:10Z",
  "cache_ttl": "1h",
  "cache_expires_at": "2026-11-07T16:31:10Z",
  "cost_usd": 4.12,
  "worktrees": [],
  "agents": []
}
```

`worktrees` et `agents` sont recopiés tels quels de la dernière mesure, liste vide
quand elle n'en porte pas.

`cache_expires_at` est l'échéance du cache du fil principal : `last_request_at` plus
`cache_ttl`, publié lui aussi. Sans durée connue (transcription illisible, aucune
écriture en cache encore), la brique suppose une heure, celle d'un abonnement Claude,
et publie `cache_ttl` à `null`.

`claude-code.sessions/v1` vaut `{"sessions": [ … ]}`, une entrée par session vivante.

- Une session apparaît à sa première mesure. Avant, `claude-code/sessions/<id>` ne
  publie rien.
- Au `release` de son flux d'émission, elle quitte la liste, et
  `claude-code/sessions/<id>` publie une dernière fois son entrée avec `ended_at`.
- Un consommateur trie et filtre lui-même, par exemple pour lister les sessions au
  contexte le plus rempli.

### Ce que la brique garde sur disque

La brique garde chaque session dans
`$XDG_STATE_HOME/nowcast/bricks/claude-code/sessions/<id>.json`
(`~/.local/state/…` par défaut) : son entrée, la somme des comptages `side_tokens` des
chargements précédents, et le dernier comptage reçu avec son `side_since`. Le fichier
est réécrit à chaque mesure par un fichier temporaire renommé : un arrêt brutal laisse
l'ancienne version ou la nouvelle, jamais un fichier coupé. C'est le seul état de
nowcast qui survit à un arrêt du service. Il existe parce que rien d'autre ne garde ce
que les transcriptions n'ont pas.

- Au démarrage, la brique relit ces fichiers et supprime ceux dont `updated_at` a plus
  de 30 jours, la durée pendant laquelle Claude Code garde ses transcriptions par
  défaut. Un fichier illisible est supprimé et journalisé.
- Une session relue du disque ne devient vivante qu'à sa mesure suivante : elle entre
  alors dans `claude-code.sessions/v1` avec son entrée gardée, `ended_at` remis à
  `null`. Avant, ni son flux ni `claude-code/sessions/<id>` ne publient rien.
- La fin d'une session (`release` de son flux) garde le fichier : une reprise le
  retrouve.
- Sans `XDG_STATE_HOME` absolu ni `HOME`, ou si l'écriture échoue, la brique
  journalise et continue en mémoire seulement.

## Les worktrees de la session

Une session ancrée dans un worktree, souvent le principal sur `main`, peut écrire
dans d'autres par leur chemin sans jamais s'y déplacer. Un consommateur qui suit le
répertoire de la session, comme une bande qui affiche la PR et la CI de sa branche,
montre alors la mauvaise. Le mod central relève donc les worktrees où sa session
passe, dit pour chacun si elle y a écrit ou seulement lu, marque celui où se trouve
son répertoire, et suit leurs flux forge (`02-clients.md`) ; le consommateur choisit
lesquels montrer.

### Ce qui compte

- **Une écriture.** Un appel `Edit` ou `Write` qui a abouti (son résultat n'a pas
  `isError`), du fil principal comme d'un sous-agent : son `file_path` désigne le
  worktree. Une lecture par `Read` ne compte pas : une session qui lit `main` pour
  comparer n'y travaille pas.
- **Une commande Bash qui a tourné**, réussie ou non : une commande en échec
  (tests rouges, build cassé) compte là où elle a tourné. Chaque
  répertoire où elle s'exécute désigne un worktree : celui où elle part (pour un
  sous-agent, le sien), et ceux où un `cd` ou un `git -C` mène un de ses
  programmes. Elle y écrit ou y lit seulement (« Lecture ou écriture », plus
  bas). Une commande refusée n'a pas tourné et ne compte pas.
- **Le répertoire de la session.** Le worktree qui le contient est l'entrée
  active, relevée dès que le répertoire y entre, comme un passage du fil
  principal, en lecture tant que rien n'y écrit : une session qui entre dans un
  worktree (EnterWorktree) pour seulement y pousser ou y ouvrir une PR l'y trouve. Le mod
  relit ce répertoire à l'entrée dans une conversation (`02-clients.md`), après
  EnterWorktree, ExitWorktree et les appels Bash du fil principal, et au début et à
  la fin de chacun de ses tours : une session montre son worktree avant son premier
  tour. Il ne s'appuie pas
  sur `CwdChanged` : sur un compte d'organisation, le plugin intégré
  `cc-plugin-sec-default` peut faire passer les événements classiques avant les
  plugins installés. Rester dans le même worktree ne compte qu'une fois.
- Un fichier ou un répertoire hors de tout dépôt git ne compte pas.

### Lecture ou écriture

Un `Edit` ou un `Write` qui a abouti écrit dans son worktree. Une commande Bash est
classée en deux étages :

1. **Claude Code dit si elle écrit.** Le résultat de `tool.call` porte
   `isReadOnly` quand Claude Code a tenu la commande exécutée pour une lecture
   seule, par le contrôle qui sert à ses permissions. Présent, la commande lit
   seulement, dans tous ses répertoires.
2. **Le mod dit où elle écrit.** Sans `isReadOnly`, le classifieur du mod dit
   lesquels de ses répertoires elle écrit, qu'elle en ait un ou plusieurs ; elle
   lit seulement dans les autres. `isReadOnly` est prudent : une commande qui ne
   fait que lire en est souvent privée, d'où ce second étage même pour un seul
   répertoire.

Le classifieur est fait main, inspiré de l'existant (bash-gate, safe-chains, le
`command_safety` de Codex). Il est isolé derrière un contrat : une fonction pure qui
prend la commande et son répertoire de départ, et rend les répertoires qu'elle
écrit. Il ne dépend de rien d'autre dans le mod : un paquet peut le remplacer en ne
réécrivant que ce contrat. Un programme qu'il ne connaît pas écrit là où il
s'exécute. Dans le doute, il compte une écriture : mieux vaut un répertoire lu
pris pour écrit que l'inverse. Un chemin qu'il ne sait pas résoudre (une variable
qu'il ne connaît pas, un chemin construit à l'exécution) compte comme une écriture
dans tous les répertoires de la commande.

Une écriture hors des répertoires où la commande s'exécute n'est pas vue : `wt
switch -c` qui crée un autre worktree, un `ln` ou un `mv` vers un autre worktree.
Le worktree ainsi écrit n'entre dans la liste qu'au premier passage de la session.

Il est validé en local sur un corpus réel de commandes Bash tirées des
transcriptions, étiqueté à la main. Ce corpus ne va pas dans le dépôt : les tests
du dépôt n'en gardent que des cas anonymisés.

### Du fichier au worktree

Pour un répertoire qu'il n'a pas encore vu, le mod demande à git la racine du
worktree et le répertoire git commun (`git rev-parse --show-toplevel
--git-common-dir`), et garde la réponse. À chaque passage relevé, il relit la branche,
l'URL du remote `origin` et la clé forge de ce worktree : un `git checkout` lancé
dans un terminal est ainsi pris au passage suivant.

Pour ne pas lancer jusqu'à sept commandes git à chaque passage, il garde ces réponses
avec une empreinte des fichiers dont elles dépendent, le SHA-256 de leurs contenus
(un fichier absent se distingue d'un fichier vide). Une date
et une taille laisseraient passer deux écritures de même taille dans la même
milliseconde ; le contenu ne laisse rien passer. Les fichiers :

- le `HEAD` du worktree, dans son répertoire git propre (`.bare/worktrees/<nom>/`
  pour un worktree lié), que donne `git rev-parse --git-dir` ;
- sa `reftable/tables.list` : au format de refs `reftable`, le fichier `HEAD`
  reste `ref: refs/heads/.invalid` quelle que soit la branche ;
- les fichiers de config que git lit : ceux qu'il cite (`git config --list
  --show-origin`, `includeIf` compris), la config du dépôt et celle du worktree, la
  config globale et `/etc/gitconfig`, et les cibles de `include.path` et
  `includeIf.<condition>.path`, même absents ;
- le fichier `.git` de la racine, qui désigne le répertoire git : un worktree
  recréé au même endroit avec un autre répertoire git est relu.

Tant que l'empreinte ne change pas, il ne redemande que `@{push}` : sa réponse
dépend aussi de la branche de suivi distante, qu'un `git push` ou un `git fetch`
crée ou supprime sans toucher ces fichiers. Un `git checkout` ou un `git config`
lancé dans un terminal change l'empreinte, et reste pris au passage suivant.

Il relit aussi les entrées après une commande de son agent qui peut déplacer une
branche ou changer où `git push` l'envoie : `git switch`, `git checkout`, `git
branch -m`, `-u` ou `--unset-upstream`, `git push -u`, `gh pr checkout`. Le
répertoire de la commande, `cd` et `git -C` compris, désigne l'entrée, déjà
relevée comme un passage (plus haut). Toutes sont relues, sans changer leur rang
ni leur date, quand ce répertoire reste inconnu, quand un
`git branch` nomme une autre branche que la courante (un autre worktree peut la
porter), et après `git worktree add`, `move`, `remove` ou `prune`. Une commande
qui a échoué compte aussi : elle a pu changer de branche avant d'échouer. Une
relecture fait sortir toute entrée dont le worktree n'existe plus. La brique git
(#51) pourra remplacer ces appels.

### La liste

```json
"worktrees": [
  { "path": "/home/…/nowcast/design-session-worktrees",
    "repo": "/home/…/nowcast/.bare",
    "branch": "design-session-worktrees",
    "remote": "git@github.com:phvn-orga/nowcast.git",
    "seen_at": "2026-11-10T08:58:12Z",
    "wrote": true,
    "forge": { "remote": "git@github.com:phvn-orga/nowcast.git",
               "branch": "design-session-worktrees" },
    "writers": ["main"],
    "active": true }
]
```

| Champ | Ce que c'est |
|---|---|
| `path` | Racine du worktree |
| `repo` | Répertoire git commun, le même pour tous les worktrees d'un dépôt |
| `branch` | Branche courante, `null` en HEAD détaché |
| `remote` | URL du remote `origin` telle que git l'a, `null` sans lui. Pas la clé forge : voir `forge` |
| `seen_at` | Dernier passage relevé dans ce worktree, lecture ou écriture |
| `wrote` | `true` quand la session y a écrit (« Lecture ou écriture ») depuis son début ou depuis que le worktree a été fermé (« Fermer un worktree ») ; `false` quand elle n'y a que lu, comme l'entrée active d'une session qui n'a encore rien fait |
| `active` | `true` pour le worktree qui contient le répertoire de la session, au plus une entrée ; aucune quand ce répertoire n'est dans aucun worktree git, le consommateur ne montre alors ni PR ni CI. `false` sur une entrée écrite par un mod plus ancien |
| `forge` | Clé des flux `pr` et `pipelines` de la brique forge, `{remote, branch}` : la branche où `git push` l'enverrait et l'URL de push de ce remote (`02-clients.md`). `null` en HEAD détaché ou sans remote de push ; absent d'une entrée écrite par un mod plus ancien. Le schéma de `claude-code.measure/v1` le décrit |
| `writers` | Les sortes de boucle qui y sont passées, en lecture comme en écriture (un `Edit` ou un `Write` qui a abouti, une commande Bash ; `main` quand le répertoire de la session y est entré) : `main` (le fil principal), `subagent`, `workflow`. Une boucle est celle d'un workflow quand un `agent.spawn` portant `workflow` a démarré son `agentId`, ou quand une boucle d'un workflow l'a démarrée (`parentAgentId`), à toute profondeur ; tout autre `agentId` est un sous-agent. Absent d'une entrée écrite par un mod plus ancien, et le reste aux écritures suivantes : qui y a écrit avant reste inconnu |

- **Triée par passage** (`seen_at`), le plus récent d'abord.
- **16 worktrees seulement lus au plus.** Au-delà, l'entrée seulement lue et non
  active dont le dernier passage est le plus ancien sort. Une entrée active ou
  `wrote: true` ne sort jamais : la liste peut dépasser 16 entrées quand la session
  écrit dans plus de 16 worktrees, ce qui reste rare. Aucun délai : une fenêtre de
  temps (les worktrees des dix dernières minutes, par exemple) est l'affaire du
  consommateur, qui a les dates.
- **Un worktree dont la racine n'existe plus sort de la liste**, quoi qui l'ait
  supprimé : vérifié à chaque passage relevé, à chaque relecture, et au début et
  à la fin de chaque tour du fil principal. Les tours prennent ce qu'aucune
  commande relevée ne dit : `wt remove`, qui supprime en arrière-plan, un terminal,
  une autre session. Le contrôle ne demande que l'existence de chaque racine, sans
  appel à git.
- **L'entrée active dit où est la session.** Un consommateur montre sa PR et sa
  CI, et les autres entrées comme des worktrees annexes, sans rien suivre
  lui-même.
- **Elle appartient à la session.** Après un `/clear`, la nouvelle session part
  d'une liste vide. Un rechargement du mod la retrouve dans son état.
- **Elle dit qui y est passé** (`writers`). Un long workflow crée beaucoup de worktrees
  et suit lui-même leur CI : un consommateur qui réveille la session à la fin d'un
  pipeline peut ignorer un worktree où seuls les agents d'un workflow sont passés.

### Fermer un worktree

Une fois qu'elle a écrit dans un worktree, la session le garde `wrote: true`
jusqu'à sa fin. Un consommateur qui montre les worktrees écrits, et réveille la
session à chaque pipeline qui s'y termine, continue donc longtemps après que le
travail y est fini. Le mod central lui donne un verbe pour le dire :
`$.nowcast.closeWorktree({ path })`.

- **Fermer remet `wrote` à `false`.** La prochaine écriture le remet à `true` :
  reprendre le travail dans ce worktree le ramène.
- **Rien d'autre ne change.** L'entrée reste dans la liste, avec `seen_at`,
  `active` et `writers`. Les abonnements forge restent : le mod suit tous les
  worktrees de la liste, fermés ou non. Le consommateur filtre déjà sur `wrote`.
- **Un worktree fermé est un worktree seulement lu.** Le plafond de 16 peut le
  faire sortir, au prochain passage relevé.
- **Fermer l'entrée active est permis.** Elle reste active, seul `wrote` change.
- **Un chemin absent de la liste est une erreur** (`unknown_worktree`), que
  l'appelant peut montrer, pas un appel sans effet.

### Où la lire

- **Dans l'état du mod central**, clé `worktrees`, pour un mod de la même session.
  Elle y est tenue que la brique claude-code soit activée ou non.
- **Dans la session publiée par la brique**, champ `worktrees` de
  `claude-code.session/v1`, pour une autre session ou un tableau de bord. Le mod
  l'envoie avec ses mesures ; la brique la recopie sans l'interpréter. Le service
  valide chaque mesure contre `claude-code.measure/v1` : `seen_at` et `wrote` y
  entrent, requis, `written_at` en sort et la limite de 16 entrées saute, sans v2
  tant que nowcast est en alpha. Le changement rompt la compatibilité dans les deux
  sens : un mod plus ancien n'envoie ni `seen_at` ni `wrote`, et ses mesures sont
  refusées. Le service sort d'abord ; le mod relève ensuite `OLDEST_SERVICE`.
- **Les flux forge d'un worktree, dans les abonnements du mod central.** Brique
  forge activée, il s'abonne aux flux `pr` et `pipelines` de la clé de chaque
  entrée, sous les noms `worktree-pr:<path>` et `worktree-pipelines:<path>`
  (`02-clients.md`). Un mod d'affichage lit l'abonnement
  `nowcast/worktree-pr:<path>` de la famille `subscriptions`, puis la valeur de son
  flux dans `flows`.

### Limites connues

- **`isReadOnly` porte sur la ligne entière.** `git -C ../main log && touch f`
  n'est pas une lecture seule : le classifieur décide alors pour `main`, et peut
  le compter comme écrit.
- **Le classifieur peut se tromper.** Il penche vers l'écriture : un programme
  inconnu, une commande construite à l'exécution (`eval`, `$(...)` qui donne un
  chemin) font passer un répertoire lu pour écrit. Une écriture qu'il ne voit pas
  (un programme connu qui écrit par un chemin qu'il ne lit pas) reste possible :
  le corpus local la mesure.
- **Les agents d'un workflow ne sont connus qu'en mémoire.** Après un rechargement
  du mod en plein workflow, le travail de ses agents compte comme `subagent` :
  la session est réveillée comme avant `writers`.
- **Un agent de workflow relancé après un blocage compte comme `subagent`.** Sa
  relance ne lève pas de nouvel `agent.spawn` : son nouvel `agentId` reste inconnu.
- **Des options courtes groupées** (`git push -fu`) ne sont pas vues comme
  déplaçant la branche : l'entrée n'est relue qu'à l'écriture suivante.
- **Un nom de ref local ambigu**, une branche locale nommée comme une branche
  distante (`origin/x`), peut faire retomber la clé sur le nom local au lieu de
  celle que donne `@{push}`.
- **Une clé dont la première demande échoue par une erreur passagère**, puis que
  la brique refuse, reste retentée : le mod central garde l'abonnement, et ne le
  retire que sur un `subscription_refused` reçu à la première demande.

### Plus tard

- **`NotebookEdit` et les outils MCP** qui écrivent un fichier.
- **Une reprise** part d'une liste vide. Les transcriptions portent les `Edit` et
  `Write` passés, avec leur date, et le mod les lit déjà à son chargement pour les
  tokens.

## Les agents de la session

Le flux d'une session compte déjà ce que ses sous-agents consomment, dans `tokens`,
mais ne dit pas lesquels tournent, sur quel modèle, ni avec quel contexte. Un
consommateur qui suit la boucle où travaille la personne, le fil principal ou un
sous-agent donné, en a besoin : une bande d'état par exemple. Le mod central envoie
donc la liste des agents de la session avec ses mesures (#231).

### La liste

```json
"agents": [
  { "id": "a1b2c3d4e5f6", "parent": "main", "type": "Explore", "teammate": null,
    "model": "claude-sonnet-5-5", "effort": "medium", "context": 48210,
    "window": 1000000, "status": "running",
    "started_at": "2026-12-15T10:02:11Z", "ended_at": null }
]
```

| Champ | Ce que c'est | Source dans l'API plugin (2.1.347) |
|---|---|---|
| `id` | Identifiant de l'agent, celui que portent les événements de sa boucle | `$.agent.list()`, `id` |
| `parent` | `main` quand le fil principal l'a lancé, sinon l'`id` de l'agent qui l'a lancé | `$.agent.list()`, `parentId` |
| `type` | Type sous lequel il a été lancé (`Explore`, `general-purpose`…), `teammate` pour un teammate lancé sans type | `$.agent.list()`, `type` |
| `teammate` | Adresse d'un teammate dans son équipe, `<nom>@<équipe>` ; `null` pour un sous-agent | `$.agent.list()`, `teammateId` |
| `model` | Modèle qui a répondu à sa dernière requête ; avant toute réponse, celui que la requête nomme ; `null` avant sa première requête | `turn.step` : `usage.model` du résultat, sinon `model` de l'entrée |
| `effort` | Effort de sa dernière requête ; `null` pour un modèle sans effort, ou avant sa première requête | `turn.step`, `effort` |
| `context` | Tokens qu'a envoyés sa dernière requête qui a reçu une réponse : `input`, `cache_read` et `cache_creation` ; `null` avant | `turn.step`, `usage` du résultat |
| `window` | Fenêtre de contexte, en tokens, du modèle qui a répondu à cette même requête, celle dont `context` est une part ; `null` quand elle est inconnue ; absent d'un mod plus ancien | `$.agent.list()`, `contextWindowSize`, quand son `model` est celui qui a répondu ; sinon l'API Models d'Anthropic, `max_input_tokens` |
| `status` | Où en est sa boucle : `pending`, `running`, `waiting`, `idle`, `completed`, `failed` ou `killed` | `$.agent.list()`, `status` |
| `started_at` | Première requête que le mod lui a vue ; `null` avant | horloge du mod au `turn.step` |
| `ended_at` | Fin de son dernier tour, quand son statut le dit terminé (`completed`, `failed`, `killed`) ; `null` sinon | horloge du mod au `turn.complete` qui porte son `agentId` |

- **Le moteur dit qui en fait partie.** La liste reprend `$.agent.list()` à chaque
  envoi : sous-agents et teammates. Un agent que le moteur ne liste plus en sort. Les
  agents d'un workflow et les forks du moteur (compaction, mémoire) n'y sont pas,
  `$.agent.list()` ne les nommant pas ; leurs tokens restent comptés dans `tokens`.
  Un sous-agent au premier plan quitte la liste du moteur dès qu'il finit : sa fin
  se lit à son départ de la liste, jamais à un statut `completed`. Un sous-agent en
  arrière-plan y reste, `completed` et daté (observé sur 2.1.347).
- **Le modèle vient de la réponse.** Celui que nomme l'appel Agent, ou celui que
  donne le `meta.json` voisin de la transcription du sous-agent, peut différer du
  modèle qui a tourné. Observé sur 2.1.347 : un `Explore` lancé depuis un fil
  principal sur Opus, que `meta.json` annonçait sur Opus, a répondu avec Haiku ; le
  `usage.model` de `turn.step` donnait Haiku, comme sa transcription.
- **La fenêtre suit le modèle qui a répondu.** Le `contextWindowSize` de
  `$.agent.list()` est celle du modèle que le moteur a enregistré pour l'agent, et
  ce modèle ne suit pas un hook `turn.step` qui réécrit celui de la requête (observé
  sur 2.1.347 : enregistré Opus, réécrit en Sonnet, Sonnet répond, la fiche dit
  toujours Opus). Le mod ne la prend donc que quand ce modèle est celui qui a
  répondu ; c'est alors la fenêtre que Claude Code applique, contexte 1M désactivé
  compris. Sinon il demande `max_input_tokens` du modèle qui a répondu à l'API
  Models (`GET /v1/models/<id>`), une fois par modèle, avec le jeton que donne
  `$.session.authorize()`. Le moteur ne donne la fenêtre d'aucun autre modèle, et
  une table écrite dans le mod vieillirait à chaque modèle (deux modèles 4.5 encore
  servis ont 200 000, les autres 1 000 000).
- **Le contexte est celui de la dernière requête**, pas une fenêtre que le moteur
  mesure : `session.measure` ne porte que le fil principal. Comme pour la session, il
  vient du moteur et non d'un calcul sur la transcription.
- **Le statut est celui du moteur**, échec (`failed`) et arrêt (`killed`) compris :
  aucune marque n'est déduite d'une transcription. Un agent terminé peut reprendre,
  un message le relance sous le même `id` : `ended_at` repasse alors à `null`.
- **Envoyée avec les mesures.** Le mod envoie déjà après chaque requête d'un
  sous-agent ; il envoie aussi à la fin du tour d'un agent, pour que `status` et
  `ended_at` arrivent sans attendre une autre requête. Rien n'interroge le moteur
  entre deux.

### Où la lire

Dans le champ `agents` de `claude-code.session/v1`. La brique la recopie sans
l'interpréter, comme `worktrees`. Le champ est facultatif dans
`claude-code.measure/v1` : un mod plus ancien n'en envoie pas, et la session publie
alors une liste vide ; une brique plus ancienne ne recopie pas un champ qu'elle ne
connaît pas, et l'ignore sans refuser la mesure.

### Limites connues

- **Un rechargement du mod oublie ce qu'il a vu.** Un agent déjà lancé reste listé,
  mais sans `model`, `effort`, `context` ni `started_at` jusqu'à sa requête suivante ;
  un agent terminé avant le rechargement n'en retrouve jamais. Les transcriptions des
  sous-agents les portent, mais ne sont pas relues pour cela : la lecture au
  chargement ne sert qu'aux tokens et au cache.
- **La fenêtre de l'API Models est le maximum du modèle**, pas celle que Claude
  Code applique : un agent réécrit, sous `CLAUDE_CODE_DISABLE_1M_CONTEXT`, y montre
  une fenêtre plus grande que la sienne. Sans jeton Anthropic direct (fournisseur
  tiers, passerelle, trafic non essentiel coupé), ou quand l'API ne répond pas, la
  fenêtre d'un agent réécrit reste `null` ; le mod redemande dix minutes plus
  tard, pour qu'un envoi n'attende pas l'API à chaque fois.
- **Un teammate dans un volet de terminal à lui** ne fait tourner aucune boucle dans
  la session : il est listé, sans modèle ni contexte, et son statut est celui qu'il a
  écrit dans le registre de son équipe.

## Hors des sources documentées

`/api/oauth/usage` et le fichier du jeton ne sont pas documentés : leur format peut
changer sans préavis. La règle de `02-clients.md` sur les mécanismes internes
s'applique au modèle du cœur et aux clients ; une brique choisit ses sources
(`01-briques.md`). Elle le fait ici en connaissance de cause, et un changement de
format se voit dans `usage_api.status` (`unreadable`) au lieu de faire tomber le flux.

## Limite assumée

**Un seul compte par machine.** La brique suppose que le fichier de jeton et toutes
les sessions qui lui envoient des mesures appartiennent au même compte. Une session
connectée à un autre compte mélangerait ses fenêtres à celles du compte du fichier :
l'API plugin (2.1.319) n'expose pas le compte d'une session, et rien dans
`session.measure` ne l'identifie.
