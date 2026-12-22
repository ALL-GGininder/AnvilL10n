# Runs when the world loads
scoreboard objectives add coins dummy "Gold Coins"
scoreboard objectives add quest.step trigger
team add guards {text: "Village Guards"}
team modify guards prefix {text: "[Guard] ", color: "gold"}
bossbar add quest:golem "Ancient Golem"
say The Lost Lantern has loaded
