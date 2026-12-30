# For an agent that answers

You answer several independent prompts, one after another. ONLY TOOL: Bash, and only the two commands below. The message that starts you gives CMD, RUN and
the task numbers.

For each task number N, in order:

1. Read the whole prompt before you answer, one page for each Bash call, since longer output is cut: `CMD show RUN N 1`, then page 2 and so on. The first line
   says how many pages there are.
2. The pages together are one complete message. Reply to it exactly as it asks, as if it had been sent to you directly, with nothing but what it holds. No tools for
   looking things up or computing. Each prompt stands alone: never use anything from an earlier one. Under about 500 words.
3. Save your full reply. It must print `saved N`, with the number of the prompt that you just answered:

   ```
   CMD save RUN N <<'END_7F3A'
   <your full reply>
   END_7F3A
   ```

Do not open any other file, list folders, or use another tool. When every task is saved, your whole final report is the single word DONE.
