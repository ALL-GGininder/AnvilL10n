title @a times 10 60 20
title @a title {"text": "The Lost Lantern", "color": "gold", "bold": true}
title @a subtitle {"text": "Chapter One"}
title @a actionbar "Press Q to drop your torch"
tellraw @a ["", {"text": "Mara", "color": "aqua"}, ": The lantern went out last night."]
tellraw @a {"text": "Click ", "extra": [{"text": "here", "color": "green", "click_event": {"action": "run_command", "command": "trigger quest.step"}, "hover_event": {"action": "show_text", "value": "Starts the quest"}}, " to help her."]}
execute as @a[scores={coins=10..}] at @s run tellraw @s {"text": "You can afford the lantern."}
tellraw @a {"text": "This long line is split \
    across two lines."}
tellraw @a ["", {"selector": "@p"}, " has ", {"score": {"name": "@p", "objective": "coins"}}, " coins."]
tellraw @a {"translate": "quest.missing", "fallback": "Follow the smoke."}
tellraw @a {"translate": "item.minecraft.lantern"}
