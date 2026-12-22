summon villager ~ ~ ~ {CustomName: "Town Guard"}
execute if entity @e[name="Town Guard"] run tellraw @a {"text": "The guard waves."}
$kill @e[name="Town Guard",tag=$(tag)]
