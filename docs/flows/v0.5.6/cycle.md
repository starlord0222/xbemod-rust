# xbeMod v0.5.6 — Main Bot 1-Cycle Automation Flow

- **Snapshot**: `v0.5.6` (`564e74e`)
- **Gambar**: `docs/flows/v0.5.6/cycle.jpg`
- **Diff dari `v0.5.5`**:
  - Judul naik ke `v0.5.6`.
  - Fase `[2] FIRST CHECK` ditambah **Sell Magic Items** (sebelum `VillageReport`) dan **Early Wall Trigger** (saat `!halted` bila `wall_cache` / storage penuh / di atas `minG/minE`).
  - Fase `[5]` ditambah **Clear Tombstones** (single highest-conf tap inside `village_diamond`) dan **Collect Loot Cart** (ROI icon -> Collect button).
- **Referensi gaya**: attach `docs/flows/v0.5.5/cycle.jpg` di Gemini Image saat generate.

## Prompt

Create a clean, ultra-crisp, modern technical flowchart infographic titled "xbeMod v0.5.6 — Main Bot 1-Cycle Automation Flow" on a dark slate blueprint background (#0D1117) with subtle grid lines, sharp vector boxes, rounded corners, clear directional arrows, and high-contrast readable sans-serif typography (no gibberish text, exact labels only).

Use a top-to-bottom 3-column serpentine layout with numbered phase badges (0 to 11):

COLUMN 1 (Left — Startup, FirstCheck & Attack):
- [0] START / RUN LOOP (gray pill): Check RunState (Running/Paused/Stopped), periodic Loot Summary Discord & log cleanup.
- [1] SYNC & MAIN VILLAGE (blue card): Ensure emulator & CoC foreground -> Ensure Main Village -> Finish pending switch / initial "Start from" account sync.
- [2] FIRST CHECK (teal card):
  • Zoom-out & center (converge_view)
  • Collect Treasury (if interval due)
  • Sell Magic Items (selected list, before report)
  • Detect TH & VillageReport (Gold/Elixir/Dark/Gems/Builders)
  • Decision diamond: "Storage Halted?"
    - YES & Upgrade eligible -> Run Wall Upgrade + Auto-Upgrade -> Re-converge & re-check halt
    - NO -> If early_wall eligible -> Run Wall Upgrade only -> Continue
- [3] CLAN CHAT (purple card): Request CC & Donate CC (runs even if halted).
- [4] ATTACK LOOP (red/orange card, conditional branch: "Not Halted OR CG Bypass"):
  • Loop 1..N attacks:
    - Check Clan Games (MV)
    - Boost Super Troop (on Attack #1)
    - Search & Attack -> Record Loot & Discord Notify
    - Check Post-Attack CG Popup -> Post-Attack Chat -> Re-check Storage Halt

COLUMN 2 (Center — Collect, Chores & Upgrades):
Arrow from [4] (and from Halt Skip branch) into:
- [5] COLLECT, GEMBOX & CLEANUP (green card):
  • Skip collectors if halted & skip-full -> Collect Gembox (includes collectors) OR Collect Resources
  • Clear Tombstones (if due, single best tap inside village diamond)
  • Collect Loot Cart (if due, icon ROI -> Collect button)
- [6] VILLAGE CHORES (amber card, vertical checklist inside):
  1. Daily Bonus
  2. Achievements
  3. Free Magic Items (+ Auto-Sell if Full)
  4. CC Forge Gold + Auto-Contribute (if >= min CC gold)
  5. Trader (Free Item + Raid Medals: P0 Ores -> P2 BB/CT -> P3 Hero/Power Pot -> P4 Research Pot)
  6. Clear MV Obstacles (Shovel-safe, >= 500k resource guard)
- [7] END-OF-CYCLE UPGRADES (orange card, if attacked OR upgrade interval due):
  • Wall Upgrade (first)
  • Auto-Upgrade (Apprentice/Potion, Buildings, Lab/Lab Potion, Blacksmith, Pet House)
  • Re-check storage halt if upgraded

COLUMN 3 (Right — Cross-Island, Capital & Account Switch):
Arrow from [7] into:
- [8] CLAN GAMES (BB Scope) (indigo card): Pick BB challenge if idle.
- [9] BUILDER BASE ROUTINE (cyan card):
  • Boat to BB -> Converge (BL/BH)
  • Routine: Collect + Clock Tower -> Clear BB Obstacles (BL/BH, Shovel-safe, >= 500k guard)
  • Upgrade: BB Walls -> Master Builder + Star Lab Priority
  • Attack: 2-Star + Surrender
  • Boat back to Main Village
- [10] CLAN CAPITAL & CG PURGE (gold card):
  • Capital Raid (Super Miner + Frost/Lightning) if Raid Weekend active
  • Pre-switch Clan Games Purge (multi-account)
- [11] END OF CYCLE / ACCOUNT SWITCH (violet card):
  • Decision diamond: "Halted?" -> SkipAttack / StopBot (single) / ExcludeFromSwitch (multi + Discord)
  • Multi-Account: Switch to next slot -> Sleep 2s (next slot) OR Sleep cycle_interval (full rotation)
  • Single-Account: Sleep cycle_interval -> Loop arrow back to [0]

Style guidelines: minimalist flat vector SaaS diagram, thin glowing colored borders per phase, clear YES/NO branch tags on diamonds, generous padding around text, aspect ratio 16:9 landscape, crisp 4K infographic.