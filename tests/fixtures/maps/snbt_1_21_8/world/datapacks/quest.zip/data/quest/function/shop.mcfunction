give @p iron_sword[custom_name={text: "Rusty Sword", italic: false}, lore=["Still sharp enough."]]
summon villager ~ ~ ~ {CustomName: "Blacksmith", Tags: ["smith"]}
execute if entity @e[type=villager, name="Blacksmith"] run tellraw @p {"text": "The blacksmith nods."}
execute if items entity @p weapon.mainhand *[custom_name={text: "Old Key"}] run say The door opens
give @p tripwire_hook[custom_name={text: "Old Key"}]
