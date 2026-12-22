tellraw @a {"text":"The bridge is out.","color":"red"}
give @p paper[custom_name='{"text":"Torn Letter"}',lore=['{"text":"The ink has faded."}']] 1
bossbar add quest:troll {"text":"Bridge Troll"}
bossbar set quest:troll name "Angry Bridge Troll"
tellraw @a {"nbt":"name","storage":"quest:data"}
tellraw @a {"text":"Read the letter","hoverEvent":{"action":"show_text","contents":{"text":"It smells of smoke"}}}
