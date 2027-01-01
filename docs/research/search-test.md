# Does a search by words find the right fact?

Measured twice on 2027-01-02, on one real store of 339 facts that hold everywhere, mostly Korean. 60 facts were drawn at random. One agent wrote a message for each in which the fact matters, without knowing how the search works: 20 with the fact's own words, 20 reworded, 20 in the other language. Another saw only the messages and wrote 6 to 10 search words for each. Every fact has three other names, written by agents that saw no message. The facts are private, so only the numbers are here.

| Way to search | Same words, first 5 | Reworded or other language, first 5 | first 10 |
| --- | --- | --- | --- |
| The message itself, first ranking | 18 of 20 | 16 of 40 | |
| The message itself, better ranking | 18 | 17 | |
| Meaning search, best of two small models | 19 | 17 | 22 |
| **Words an agent chose, better ranking** | **19** | **30** | **35** |
| The same with meaning search added, best of six ways | 19 | 33 | 34 |

Hive shows an agent the first ten, so 35 of 40 (88 percent) is what it gets. Without other names it was 28.

**The first run was too kind.** Only the 60 tested facts had other names, which lifted them above the rest. It showed 35 of 40 in the first five, and a review caught it. The table is from the second run.

**Decision: no meaning search in 0.17.0.** The plan wanted it if words found fewer than 90 percent. They find 88, so that line was missed by one question. But adding meaning search did not help among the ten that are shown, and alone it finds far less, so it is not the cure. What helps is that the agent chooses the words and that facts have names in both languages. Hive tells agents to do both.

- An old Hive measured 93 to 97 percent for meaning search, with paraphrase-multilingual-MiniLM-L12-v2. That was among 30 documents. The same model found 15 of 40 here in the first run, among 339.
- Models tried: that one, granite-embedding-107m-multilingual, multilingual-e5-small and potion-multilingual-128M. Larger ones were not tried.
- Shown without being asked, where no agent chooses words, the right fact came with 18 of 20 messages that use its words and 12 of 40 others. 5 of 15 messages that needed no fact got one or two.

Limits: one person's facts, messages written by a model, 60 questions, so a difference of two or three says nothing. How often agents really search is not measured here.
