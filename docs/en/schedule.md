# Schedule

[ZeroOS](../../README.md) · **English** · [Català](../ca/schedule.md) · [Español](../es/schedule.md)

The board can start and stop programs, turn on computers, or restart itself, at certain times. In "Schedule", on the
[administration page](administration.md), press "Add job" and choose when and what: every few
minutes or hours, every day, on some days of the week, or once a month. The next times are shown
before saving it. Each job can be switched off without removing it, or done at once to try it out, and
the table tells how it went the last time.

The jobs are in `crontab.txt`, in the root of the card, with the format of the cron of Linux. In "Text"
the whole file can be edited:

    # minute hour day month weekday  what
    0 8 * * 1-5       start lights on
    0 23 * * *        stop lights
    */15 9-17 * * *   start storage
    0 8 * * 1-5       wake Office
    # 0 4 * * 0       reboot

Each field can be `*`, a number, a range such as `1-5`, a list such as `1,15`, or steps such as `*/15` and
`8-20/2`. Months and weekdays can also be `jan` or `mon`, and Sunday is 0 or 7. If both the day of the
month and the weekday are chosen, either of them is enough. `@hourly`, `@daily`, `@weekly`, `@monthly` and
`@yearly` can be used too. A line with a `#` in front is a comment or, if it would be a job without it,
one that is switched off.

What can be done is:

| Command                         | What it does                                        |
| ------------------------------- | --------------------------------------------------- |
| `start <program> [arguments]`   | Starts it, unless it is already running             |
| `stop <program>`                | Stops it, if it is running                          |
| `restart <program> [arguments]` | Starts it, stopping it first if it is running       |
| `wake <computer>`               | Turns on a computer of the local network            |
| `reboot`                        | Restarts the board, if it has been on for 5 minutes |

It is the same as doing it in "Programs": a program that fails is started again, without waiting for the
next time. The arguments are a text that the program gets with `process::arguments()`.

The computers are those of "Wake", in "Network", on the [administration page](administration.md): the job has the name that they have there, and
changes with it. The board does not know whether the computer has turned on.

The times are those of the [time zone](network.md) of the board. When the clocks go forward, a job
at a time that does not exist that day is done right after the change; when they go back, it is not done
twice. The board needs to know the time: until the network tells it, nothing is done, and what should have
been done while the board was off is not done later. Each job that is done leaves a line in the
[log](log.md). There can be up to 100 jobs.
