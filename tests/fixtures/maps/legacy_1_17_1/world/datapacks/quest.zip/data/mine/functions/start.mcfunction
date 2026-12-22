tellraw @a ["",{"text":"Foreman","color":"gold"},": The lift is broken."]
execute if entity @a[nbt={Inventory:[{tag:{display:{Name:'{"text":"Lift Gear"}'}}}]}] run title @a title {"text":"Lift repaired"}
give @p gold_nugget{display:{Name:'{"text":"Lift Gear"}'}} 1
