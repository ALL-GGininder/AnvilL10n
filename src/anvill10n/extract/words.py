"""常見的英文單字。指令的對象寫成這些字時，多半是寫錯的選擇器或地圖裡的角色，不是玩家。

記分板與隊伍裡的這些字，指令也用過它的分數時，是計時器、階段之類的假玩家；不在表裡的都當成玩家。

當成玩家的話，含有這個字的句子全都不會翻譯。名稱比對不分大小寫，這裡一律小寫、至少 3 個字母。
人名（例如 Tom）不列，因為真的可能是玩家。
"""

_WORDS = """
the and but for nor yet not with without within into onto from off out over under above below upon about across after
again against ago all almost alone along already also although always among another any anybody anyone anything anywhere
are aren around away back because been before begin behind being beneath beside besides best better between beyond both
bottom but can cannot could did does doing done down during each early either else end enough even ever every everybody
everyone everything everywhere except far few finally first following former forth forward found four five six seven
eight nine ten eleven twelve twenty hundred thousand further get gets getting give given gives goes going gone gonna got
had half has have having hello help hence her here hers herself hey him himself his hold how however inside instead its
itself just keep kept last late later least left less let lets like likely little long look lot lots made make makes
many may maybe mean middle might mine more most much must myself near nearby nearest nearly need needs never new next
nice nobody none nothing now nowhere often okay old once one ones only other others otherwise ought our ours ourselves
outside own part past per perhaps please quite rather ready real really right said same say says second see seem seen
self several shall she should side since some somebody someone something sometimes somewhere soon still stop such sure
take taken than thank thanks that their theirs them themselves then there therefore these they thing things third this
those though three through thus till time times today together tomorrow tonight too top toward towards true try turn
twice two unless until use used using very wait want wants was way ways well went were what whatever when whenever where
wherever whether which while who whoever whole whom whose why will wish won would yes yesterday you your yours yourself
yourselves zero

accept act activate add answer appear arrive ask attack avoid awake become believe bleed block break breathe bring build
burn buy call care carry cast catch cause change charge chase check choose claim clean clear climb close collect come
complete continue control cook cover craft create cross cry cut dance dead death deal defeat defend deliver destroy die
dig disappear discover dodge door draw drink drive drop eat enter equip escape examine exit explore face fail fall feed
feel fight fill find finish fire fix flee flip float fly focus follow forget forgive free freeze gather grab grow guess
hang happen harvest hate head heal hear hide hit hunt hurry hurt ignore join jump kick kill know land laugh launch lead
learn leave lie lift light listen live load lock loot lose love meet mind miss mix mount move obey offer open pass pay
pick place plant play point pray press protect prove pull punch push put quit raise reach read receive release remain
remember remove rename repair repeat reply rescue reset resist respawn rest restart return reveal ride ring rise roll
run save scare scream search seek sell send serve set shake share shoot shop shout show shut sing sink sit skip slash
slay sleep slide smash smell smile sneak speak spend spin split spread stand start stay steal step stick strike strong
struggle study succeed suffer summon support survive swap swim swing switch talk target taste teach tell test think
throw tie touch trade train travel trigger trust turn type unlock upgrade vanish visit vote wake walk warn wash watch
wear welcome whisper win wonder work worry write

ancient angry arcane bad big black blessed blind blue brave bright broken brown calm cold common corrupted crazy cursed
cute cyan dark deep different dirty dry easy empty enchanted epic eternal evil extra famous fast final fine flying
forbidden forgotten fresh friendly frozen full funny ghostly giant golden good gray great greedy green grey happy hard
haunted heavy hidden high holy hot huge hungry important invisible iron large lazy legendary lime lonely lost loud low
lucky mad magenta magic magical main mighty missing mysterious mystic mystical noble normal orange ordinary perfect
pink poor powerful purple quick quiet random rare red rich royal rusty sacred sad safe scary secret shiny short sick
silent silver simple sleepy slow small smart soft special stormy strange stupid sweet tall tiny tired ugly undead unknown
warm weak weird wet white wild wise wooden wrong yellow young

adventurer admin alchemist angel animal apprentice archer armorer army assassin astronaut author baby baker bandit banker
barbarian bard bartender bear beast beggar bishop blacksmith boss boy brewer brother builder butcher butler captain cat
champion chef chicken chief child children citizen civilian cleric clerk clown coach collector commander companion cook
cow cowboy crafter creature creeper crew criminal crowd cultist dad daughter dealer demon detective devil doctor dog
dragon driver druid duke dwarf elder elf emperor enchanter enderman enemies enemy engineer entity explorer fairy family
farmer father fighter fisherman fletcher florist fool fox friend friends gambler gamer gardener gatekeeper general genie
ghost girl gladiator goat goblin god goddess golem governor grandfather grandma grandmother grandpa guard guardian guards
guest guide guy healer helper herald hermit hero heroes herobrine horse host human hunter husband innkeeper inventor
jailer janitor jester judge keeper kid king kings knight knights lady leader leatherworker librarian lord maid man
manager master mayor mechanic medic men merchant messenger miner minion minions minotaur mob mobs mom monk monster
monsters mother musician mystery narrator necromancer neighbor ninja npc nurse officer ogre oracle orc owner paladin
parrot parent partner passenger patient peasant people person pet phantom pig pillager pilot pirate player players poet
police postman president priest priestess prince princess prisoner professor prophet protector queen rabbit ranger rat
rebel receptionist reaper robot rogue ruler sage sailor saint samurai scholar scientist scout sentinel sergeant servant
shaman shark sheep shepherd sheriff shopkeeper sister skeleton slave slime smith snake sniper soldier soldiers son
sorcerer soul spectator spider spirit spy squid stranger student survivor teacher team teammate thief thieves tourist
trader traitor traveler traveller trainer trickster troll tutorial undertaker uncle vampire victim viking villager
villagers villain visitor wanderer warden warlock warrior watchman wife winner witch wither wizard wolf woman women
worker workers zombie zombies

air altar anvil apple area arena armor arrow arrows attic axe badge bag banner bar barn barrel base basement basket
battle beach beacon bed bedroom bell bird blade blood boat body bomb bone book books boots bottle bow bowl box bread
bridge brick bucket building button cabin cage cake camp candle cannon canyon car card carpet cart castle cauldron cave
cellar cemetery center chain chair chamber chapel chapter chest chests church circle city clay cliff clock cloud clouds
club coal coast code coin coins color compass cookie copper core corner corridor cottage course court cow crate crown
crypt crystal cup curse curtain dagger damage danger day days deck desert desk diamond diamonds dimension dirt display
district dock doors dream dungeon dust ear earth east egg elevator emerald energy engine entrance error event exam
experience eye eyes factory farm feather feet fence field finger fish flag flame flesh floor flower flowers foot forest
fort fortress fountain fuel furnace game garden gate gates gem gems gift glass gloves glow goal gold grass grave
graveyard gravity ground group gun hall hallway hammer hand hands harbor hat hatch heart hearts heaven hell helmet hill
hint history hole home honey hook hope hospital hotel hour hours house ice idea ingot inn intro inventory island item
items jail job journal journey jungle key keys kingdom kitchen knife ladder lake lamp lantern lava law leaf leaves
legend legs letter level lever levels library life lights line lines list lobby location log machine magma mail mansion
map maps mark market mask maze meadow meat medicine memory menu message meteor mill mine minecart minute minutes mirror
mission money monument moon morning mountain mountains mouth mud mushroom music name names nation nature nether night
nights noise north note notes number oasis ocean office oil ore outpost page pages paint painting palace paper park path
pearl pie piece pieces pillar pit planet plate platform plaza pocket poison pond pool port portal position potion
potions pottery power present prison prize problem puzzle puzzles pyramid quarry quest quests question radio rail rain
reason record redstone region relic reward rewards ring river road rock room roof rooms root rope round row rubble ruin
ruins rule rules sand scene school score scroll sea season secrets seed sewer shadow shadows shard shelf shield ship ships
shore shrine sign signal silence sky smoke snow song sound soup south space spawn spawner spawnpoint spell spells sphere
spot spring square staff stage stair stairs star stars state station statue steel stone stones storage storm story
street sugar suit summer sun swamp sword swords symbol system table tavern tea teleport teleporter temple tent theater
throne ticket timer title toilet token tomb tool tools torch torches tower town track trail trap traps treasure tree
trees trial tunnel universe valley vault village villages voice void volcano wagon wall walls wand war warehouse warning
warp water waterfall wave waves weapon weapons weather week well west wheat wheel wind window wing wings winter wood
woods word words world worlds yard year years zone

ban command commands console data effect enchant experience false gamemode kit msg null pardon scoreboard score tag
tellraw whitelist

active amount angle animation attempt attempts average balance bonus bosses bossfight bullet bullets calculation
capacity capture category chance charges checkpoint checkpoints combo completed completion constant cooldown cooldowns
count countdown counter counters current cutscene cycle deaths debug delay delayed detection dialogue difficulty digit
digits direction disabled distance divide duration elapsed ember embers enabled ended ending entities extreme factor
failed finished fired flags frame frames frequency gameplay global goals growth handler hardcore health height highest
highscore holder hunger ignition index infection initialized input insane interval invalid killed kills laps layer
leaderboard length limit lives loading local loop loops loser lowest mana math maximum measure minimum mode modes
modifier modulo movement multiplier multiply negative objective objectives offline offset online output pause paused
percent percentage phase phases playing points positive pressure previous price progress prompt quantity quota ranking
rate ratio relics reload remainder remaining request respawning result results resume rewind rotation rounds sanity
schedule scoring secondary seconds sequence session settings setup shots size spawning speed speedrun stamina started
starting statistics stats status stock stopwatch streak subtract success sum survivors temp temporary thirst threshold
tick ticks timeout timers tmp tokens total totals tracker transition tries triggered turns updated value values variable
variables velocity version volume waiting width winners wins yaw
"""

COMMON = frozenset(word for word in _WORDS.split() if len(word) >= 3)
