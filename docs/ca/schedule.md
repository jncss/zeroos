# Tasques programades

[ZeroOS](../../README.ca.md) · [English](../en/schedule.md) · **Català** · [Español](../es/schedule.md)

La placa pot engegar i aturar programes, engegar ordinadors, o reiniciar-se, a certes hores. A "Schedule", a la
[pàgina d'administració](administration.md), prem "Add job" i tria quan i què: cada tants minuts o
hores, cada dia, alguns dies de la setmana o un cop al mes. Abans de desar-ho es veuen les properes
vegades. Cada tasca es pot apagar sense treure-la, o fer-la a l'instant per provar-la, i la taula diu com
va anar l'última vegada.

Les tasques són a `crontab.txt`, a l'arrel de la targeta, amb el format del cron de Linux. A "Text" es
pot editar tot el fitxer:

    # minute hour day month weekday  what
    0 8 * * 1-5       start lights on
    0 23 * * *        stop lights
    */15 9-17 * * *   start storage
    0 8 * * 1-5       wake Oficina
    # 0 4 * * 0       reboot

Els camps són minut, hora, dia, mes i dia de la setmana. Cadascun pot ser `*`, un número, un interval com
`1-5`, una llista com `1,15`, o passos com `*/15` i `8-20/2`. Els mesos i els dies de la setmana també poden
ser `jan` o `mon`, en anglès, i el diumenge és 0 o 7. Si es trien alhora el dia del mes i el de la setmana,
n'hi ha prou amb un dels dos. També serveixen `@hourly`, `@daily`, `@weekly`, `@monthly` i `@yearly`. Una
línia amb `#` al davant és un comentari o, si sense el `#` seria una tasca, una tasca apagada.

El que es pot fer és:

| Ordre                            | Què fa                                              |
| -------------------------------- | --------------------------------------------------- |
| `start <programa> [arguments]`   | L'engega, si no està ja en marxa                    |
| `stop <programa>`                | L'atura, si està en marxa                           |
| `restart <programa> [arguments]` | L'engega, i abans l'atura si està en marxa          |
| `wake <ordinador>`               | Engega un ordinador de la xarxa local               |
| `reboot`                         | Reinicia la placa, si fa 5 minuts que està engegada |

És el mateix que fer-ho a "Programs": un programa que falla es torna a engegar, sense esperar la vegada
següent. Els arguments són un text que el programa rep amb `process::arguments()`.

Els ordinadors són els de "Wake", a "Network", a la [pàgina d'administració](administration.md): la tasca porta el nom que hi tenen, i
canvia amb ell. La placa no sap si l'ordinador s'ha engegat.

Les hores són les de la [zona horària](network.md) de la placa. Quan s'avança el rellotge, una tasca
d'una hora que aquell dia no existeix es fa just després del canvi; quan s'endarrereix, no es fa dues
vegades. La placa ha de saber l'hora: fins que la xarxa no la hi diu no fa res, i el que s'havia de fer
mentre estava apagada no es fa més tard. Cada tasca feta deixa una línia al [registre](log.md). Hi pot
haver fins a 100 tasques.
