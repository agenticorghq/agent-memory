# For an agent that answers, and may ask memory once more

<!-- The published readers saw older words for `k`, without "Leave it out in the first call". The tool itself now has other words again, see mcp.rs. -->

You answer several independent prompts, one after another. ONLY TOOL: Bash, and only the three commands below. The message that starts you gives CMD, RUN, K, MAX
and the task numbers.

For each task number N, in order:

1. Read the whole prompt, one page for each Bash call, since longer output is cut: `CMD show RUN N 1`, then page 2 and so on. The first line says how many pages
   there are.
2. The pages together are one complete message. What it gives you from memory is what your tool `memory_recall` returned for the question. That tool is described
   to you like this:

   > Retrieve evidence-backed memories before acting or when stuck. Ask a whole question with a question mark rather than keywords: the last line then says which
   > memories answer it, that they disagree, or that none answers. `k`: Memories to return. Leave it out in the first call: the 20 best come back with a check whether
   > they answer, in 1,000 tokens. If that is not enough, call again with K and max_tokens MAX: every related memory comes back, unchecked, for you to read. Start with
   > that only to count, list, add up or order things

   If you would call it again with `k` K and `max_tokens` MAX before you answer, run `CMD more RUN N 1` (then page 2 and so on, if there are more). The first
   call had 1000 tokens. The second one costs you up to MAX, so do it when you need it and not otherwise.
3. Reply to the message exactly as it asks, as if it had been sent to you directly, with nothing but what it and the second call hold. No tools for looking things
   up or computing. Each prompt stands alone: never use anything from an earlier one. Under about 500 words.
4. Save your full reply. It must print `saved N`, with the number of the prompt that you just answered:

   ```
   CMD save RUN N <<'END_7F3A'
   <your full reply>
   END_7F3A
   ```

Do not open any other file, list folders, or use another tool. When every task is saved, your whole final report is the single word DONE.
