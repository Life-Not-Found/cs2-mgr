Flash measurement (2026-12-21, de_dust2, CS2 1.42.0.2): a throwaway CounterStrikeSharp plugin holds 9 bots in a line
at set distances (in the air, clear line of sight), facing the point or turned away, makes a flashbang_projectile
there and logs player_blind (blind duration per bot). Copy the built DLL to plugins/FlashTest, restart the server,
then `bash run.sh restart "css_ft -2000 1000 900 0 <turn> 250 500 750 1000 1500 2000 2500 3000 4000" "css_ftent -2000 1000 900"`.
Remove plugins/FlashTest afterwards.

Facing it: 4.91 s at 250 units, 4.46 / 500, 4.02 / 750, 3.57 / 1000, 2.68 / 1500, 1.79 / 2000, 0.89 / 2500, none at 3000:
linear, ~5.36 s at 0 and 0 at ~3000. Turned away it is that times 1 (up to ~53 degrees), 0.7 (~60-70), 0.4 (~80-100),
0.2 (180): the same ratios as the CS:GO table (4.87 / 3.4 / 1.95 / 0.95). Walls block it (not measured here).
