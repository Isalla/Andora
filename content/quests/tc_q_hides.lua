-- TESTQUEST (not productive) — collect/deliver over existing Item-Definitions
-- (017_loot_v1.sql: wolf_hide, wolf_meat). REPLACE 'TC_TEST_NPC' with an
-- npc_definitions content_id of your realm DB.
quest = {
    id = "tc_q_hides",
    title_key = "quest.tc_q_hides.title",
    description_key = "quest.tc_q_hides.description",
    giver = 'TC_TEST_NPC',
    turn_in = 'TC_TEST_NPC',
    requirements = { level = 2 },
    rewards = { exp = 25, idia = 10 },
    objectives = {
        { id = "o_hides", type = "collect", target = "wolf_hide", required = 3 },
        { id = "o_meat", type = "deliver", target = "wolf_meat", required = 2 },
    },
}

-- Verhalten (docs/Lua-Scripting-System.md §24.2): Handler heißt wie das Event,
-- filtert selbst nach `ctx`; `notice` ist die einzige ausgeführte V1-Aktion
-- (§24.4) und geht an den Spieler des Eventkontexts.
function quest_accepted(ctx)
    if ctx.quest_id ~= "tc_q_hides" then return end
    andora.request("notice", { text = "Auftrag angenommen: 3 Felle sammeln, 2 Fleisch abliefern." })
end

function quest_completed(ctx)
    if ctx.quest_id ~= "tc_q_hides" then return end
    andora.request("notice", { text = "Auftrag erfüllt: Felle und Fleisch sind übergeben." })
end

return quest
