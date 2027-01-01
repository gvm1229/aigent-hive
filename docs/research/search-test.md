# Does a search by words find the right fact?

Measured on 2027-01-02, on one real store of 339 facts that hold everywhere, mostly Korean. 60 facts were drawn at random. One agent wrote a message for each in which the fact matters, without knowing how the search works: 20 with the fact's own words, 20 reworded, 20 in the other language. Another wrote three other names per fact. A third saw only the messages and wrote 6 to 10 search words for each. The facts are private, so only the numbers are here.

Found means: among the first five.

| Way to search | Same words | Reworded or other language |
| --- | --- | --- |
| The message itself, first version | 19 of 20 | 17 of 40 |
| The message itself, better ranking | 19 | 20 |
| Meaning search, best of four small models | 18 | 18 |
| Both together | 19 | 24 |
| **Words an agent chose, better ranking** | **19** | **35** |
| The same without other names | 19 | 22 |
| The same with meaning search added | 19 | 34 |

- The ranking was chosen on half of the questions. On the other half the chosen way found 17 of 20, on the first half 18 of 20.
- The program itself finds 34 of 40, because facts that say nearly the same take one place.
- Models: granite-embedding-107m-multilingual, multilingual-e5-small, paraphrase-multilingual-MiniLM-L12-v2, potion-multilingual-128M. Larger ones were not tried.
- Shown without being asked, where no agent chooses words, the right fact came with 18 of 20 messages that use its words and 13 of 40 others. 4 of 15 messages that needed no fact got one or two.

**Decision.** No meaning search in 0.17.0. The plan wanted it if words found fewer than 90 percent. They find 88, and the models find far less and do not help when added. What helps is that an agent chooses the words and that facts have names in both languages, so Hive tells agents to do both.

Limits: one person's facts, messages written by a model, 60 questions. Agents that forget to search are not measured here.
