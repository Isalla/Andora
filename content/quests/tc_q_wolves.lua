-- TESTQUEST (not productive) — Andora Quest-System V1, Lua-Format §27.9.
-- Loadable via <CONTENT_ROOT>/quests/*.lua (main.rs). REPLACE the two
-- 'TC_TEST_NPC' tokens with an existing npc_definitions content_id of your
-- realm DB (giver/turn_in and kill-target are validated against the
-- actually loaded NPC-/Monster-Content, §27.8 — never a Clientclaim).
quest = {
    id = "tc_q_wolves",
    title_key = "quest.tc_q_wolves.title",
    description_key = "quest.tc_q_wolves.description",
    giver = 'TC_TEST_NPC',
    turn_in = 'TC_TEST_NPC',
    requirements = { level = 1 },
    rewards = { exp = 12, idia = 8 },
    objectives = {
        { id = "o_wolves", type = "kill", target = "TC_TEST_NPC", required = 3 },
    },
}

-- Verhalten (docs/Lua-Scripting-System.md §24.2): eine Datei ist Definition
-- UND Verhalten. Die Handler heißen wie das Event und filtern selbst nach
-- `ctx` (Route V1: jedes Quest-Skript wird für beide Quest-Events
-- registriert). `andora.request("notice", …)` ist die einzige in V1
-- ausgeführte Aktion (§24.4); der Empfänger kommt ausschließlich aus dem
-- Eventkontext, nie aus diesem Skript. Der Realm wartet auf nichts — die
-- Zeile erscheint, wenn der nächste Welt-Tick die Request ausführt.
function quest_accepted(ctx)
    if ctx.quest_id ~= "tc_q_wolves" then return end
    -- emit ist in V1 nur Betreiber-Log (kein ausgeführter Effekt).
    andora.emit("quest_accepted", { quest = ctx.quest_id })
    andora.request("notice", { text = "Auftrag angenommen: Erlege die Wölfe." })
end

function quest_completed(ctx)
    if ctx.quest_id ~= "tc_q_wolves" then return end
    andora.request("notice", { text = "Auftrag erfüllt: Die Wölfe sind erledigt." })
end

return quest
