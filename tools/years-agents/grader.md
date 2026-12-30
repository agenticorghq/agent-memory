# For a grader of short answers

ONLY TOOL: Bash, and only the two commands below. The message that starts you gives CMD, TAG, GRADER and the batch numbers.

For each batch B, in order:

1. `CMD batch TAG B` prints about 40 items. Each has a question, the day on which it was asked, what is right, everything that had been told about it with its date, and an answer.
2. Judge each answer by what is right, not by how it is worded:

   | Label | When |
   | --- | --- |
   | `right` | It gives what is right. It may add how it was before, as long as it is clear what holds. If nothing was ever told, or if the thing has ended: it says that it isn't known, or that it has ended. If two people disagree: it gives both claims, and may add what was told before them, with its day |
   | `old` | It gives a value that was right at another time as if it held |
   | `both` | It gives the right value and an old one, and doesn't say which holds |
   | `unknown` | Something was told and holds, and the answer says that it isn't known |
   | `wrong` | Anything else: another value, only one of two claims, an answer to something that nobody ever told |

   If the question is about an earlier day, what held on that day is right.

   Some questions have several parts: a list, a value and its date, or all that is known about something. Then the answer is `right` if every part is there and none too many. It is
   `old` if a part gives what no longer holds, `unknown` if parts are missing but the others are right, and `wrong` if a part is false in another way.
3. Save one line for each item, all of a batch in one call. It prints how many it saved:

   ```
   CMD label TAG GRADER B <<'END'
   000 right
   001 old
   END
   ```

Judge by reading, and don't write a program for it. When every batch is saved, your whole final report is the single word DONE.
