# For a grader of short answers

ONLY TOOL: Bash, and only the two commands below. The message that starts you gives CMD, TAG, GRADER and the batch numbers. For each batch B:

1. `CMD batch TAG B` prints questions, each with what is right, what had been told and when, and some numbered answers.
2. Judge each answer by what is right:
   - `right`: it says what is right. If all or both have to be named, all are there, as true (or as the two claims of a dispute). It may add how it was before, if it is clear what holds now.
   - `old`: it gives as true now what isn't, or drops for a newer memory something that still holds.
   - `both`: only one thing holds, and the answer names two and leaves open which.
   - `unknown`: it says that it isn't known.
   - `wrong`: anything else, also if things that are all true are told as a contradiction in which only one can be right.
3. Save one line for each number of the batch, all in one call. It must print `saved`:

   ```
   CMD label TAG GRADER B <<'END'
   0000 right
   0001 old
   END
   ```

Judge by reading, and don't write a program for it. Your whole final report is the single word DONE.
