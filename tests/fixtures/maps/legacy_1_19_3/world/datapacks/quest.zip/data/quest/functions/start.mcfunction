tellraw @a ["",{"text":"Old Tom","color":"yellow"},{"text":": Mind the well, traveler."}]
tellraw @a {"text":"Open the gate","clickEvent":{"action":"run_command","value":"/trigger gate"},"hoverEvent":{"action":"show_text","contents":"Costs one key"}}
title @a title {"text":"Chapter Two"}
scoreboard objectives add keys dummy "Keys Found"
give @p stick{display:{Name:'{"text":"Magic Wand"}',Lore:['{"text":"Hums quietly."}']}} 1
tellraw @a {"text":"It\u2019s dark \u0026 cold."}
