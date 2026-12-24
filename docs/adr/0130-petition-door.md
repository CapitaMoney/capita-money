# ADR 0130 – The petition door

Status: built 2026-12-24 (task 2.87), **switched off** (`petition.on = false`) until the owner has seen it.

## Context
Rule 22 (owner, O116): a petition of the members opens a discussion, the discussion leads to research, the research to a proposal, the proposal to a secret vote. Numbers by C117; core rules keep the three hurdles of O102 (law, research, 75 % of the votes). In the alpha the owner decides: nothing here changes a rule by itself.

## Decision
A pallet of its own, `pallets/petition` (index 32), that uses the secret ballot (ADR 0035) for everything secret.

**The way of a petition.** Each step has a shortest time and is written down with its day, for good:

| Stage | Who | Time |
|---|---|---|
| Collecting | members sign | 90 days for all petitions on a topic together |
| Discussion | members | at least 30 days |
| Research → report | authority: lawful? supported by research? where is it? | at most 180 days |
| Report is public | everybody | at least 30 days, ordinary rules 14 |
| Proposal written | authority: the exact words of the vote | at most 180 days |
| Proposal is public | everybody | 14 days |
| Vote | secret poll, yes or no | 30 days |

It ends as accepted, rejected, too few votes, not counted, not supported, unanswered, or taken down. „Accepted" is a record. The rule changes when the authority changes it.

**Numbers.** Signatures: 2 % of the verified members, at least 20. Votes needed: 10 %, at least 7; a core rule twice as many. Ordinary rules: more yes than no. Core rules: 75 % yes, and not at all if research does not support the change. A change that is not lawful ends at the report. All of it stands in `rules/alpha.toml` under `petition.*`.

**Topics.** Every rule of the register is a topic; „something new" is one more. Whatever `petition.ordinary` does not name is core: forgetting a rule raises the hurdle, it never lowers it.

**Signatures.** No account signs. The phone proves with the ballot's own secret and key: „I am on this list, and this is my only signature under this petition". Public is the number. The same person has another tag under every petition, and another again for opening one, so nobody can join them up on the chain. The phone remembers by itself what it signed and never asks the network for a tag it has not sent. (The node a signature goes through sees the connection it came by, as with a ballot: ADR 0035.) The proof of an opening is bound to every word of it. The app sends after a random wait of up to ten minutes, and asks for a look into the camera first, like a vote (ADR 0053).

**Rolls.** Signatures need a list that stands still. Every 30 days the chain freezes the census into a „roll" (root, version, number of members). A petition rests on the roll it was opened on, to its end. With fewer people in the census than a petition needs signatures there is no roll: nothing could come of it, and a tag would hide nobody.

**In the app.** Only on the list of polls and in the vote history, and only where the network has the door open. Nothing on the home screen.

## Attacks looked at (each has a test in `pallets/petition/src/tests.rs`)

| Attack | What happens |
|---|---|
| Signing twice; from two devices; after joining again with a new secret | One person has one place in the census, a roll has one secret per place, a secret has one tag per petition. |
| Flooding with petitions | One opening per person and roll. 10 openings and signatures per block; a full block looks at no more proofs. |
| The same topic in other words | A topic is chosen from the list, not written. Petitions on one topic collect side by side, and one goes on. |
| A core change under an ordinary topic | The report can say „this is about a core rule": the higher hurdles hold from then on. Nothing lowers them. |
| A small group uses up the yearly turn | Others may join in for 45 days; the one with the most signatures goes on. Too few signatures: no rest of a year, only the time until the 90 days are over. |
| Members leave while signatures are collected | The number needed is fixed at the opening, by the roll. The votes needed are fixed when the poll opens. |
| The authority does not answer | After 180 days it ends as „unanswered", for everybody to see, and the topic is free. |
| No council of trustees is ready | The proposal waits and the chain tries again every hour. |
| Unlawful words, or a private person in them | The authority takes the words down; that, when and why stays public. The question of its poll goes too. |

## Fresh review
Somebody who had not written it read it and found no way to sign twice, to reuse a proof or to lose a petition, but ten smaller holes, all repaired: phones asked their node for their own tag before signing; an ordinary topic could carry a core change; the question of a poll outlived the words taken down; a roll of one person; a topic that stayed closed after the only petition was taken down; leaders without enough signatures; a longer `petition.collect` outliving the kept census; an app that offered a door already shut; a weight with one proof instead of two; ids of 64 letters.

## Consequences
+ Members can bring anything to a vote without a name and without asking anybody.
+ The ballot carries no second secret, no second key, no second tree.
− **The authority has great weight in it:** it judges law and research and writes the words of the vote. It cannot stop a petition in silence, only in public. Offene Frage: who judges the research once there is more than one person.
− Whoever joins, or gets a new phone, waits up to 30 days for the next roll before signing petitions opened from then on.
− One opening closes its topic to others from day 45 to day 90, even without a signature.
− The five petitions with the most signatures on a topic hold their place; if all five were taken down, a sixth that had enough would not move up.
− A signature cannot be taken back, and there is no safe PIN for it (ADR 0054): somebody forced to sign has signed. The vote that decides is protected.
− Words taken down stay in old blocks.
− Tags and signatures are kept for good, about 100 bytes each.
− The weights are the ballot's measured proof plus reads and writes; the pallet has no benchmark of its own yet.
