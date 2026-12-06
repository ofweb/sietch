Added schedules to plans: `every 2h`, `hourly`, `daily 03:00`, `weekly sun
03:00` or `manual`. Missed runs catch up once after the computer wakes, failed
runs retry with backoff, and `when = { ac_power = true, metered = false }`
makes a plan wait for the right conditions.
