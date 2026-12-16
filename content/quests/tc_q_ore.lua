-- TESTQUEST (not productive) — repeatable collect over iron_ore
-- (017_loot_v1.sql). REPLACE 'TC_TEST_NPC' with an npc_definitions content_id.
quest = {
    id = "tc_q_ore",
    title_key = "quest.tc_q_ore.title",
    description_key = "quest.tc_q_ore.description",
    giver = 'TC_TEST_NPC',
    requirements = { level = 1 },
    repeatable = true,
    rewards = { exp = 15 },
    objectives = {
        { id = "o_ore", type = "collect", target = "iron_ore", required = 4 },
    },
}

-- Verhalten (docs/Lua-Scripting-System.md §24.2): eine Datei, zwei Rollen —
-- oben die Definition für den Datenlader, hier die Handler für die Kaskade.
function quest_accepted(ctx)
    if ctx.quest_id ~= "tc_q_ore" then return end
    andora.request("notice", { text = "Auftrag angenommen: 4 Eisenerz sammeln." })
end

function quest_completed(ctx)
    if ctx.quest_id ~= "tc_q_ore" then return end
    andora.request("notice", { text = "Auftrag erfüllt: Das Eisenerz ist abgegeben — erneut möglich." })
end

return quest
