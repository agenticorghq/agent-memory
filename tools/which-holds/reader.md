# For an assistant with a memory

ONLY TOOL: Bash, and only the two commands below. The message that starts you gives CMD, SPLIT, W, SEED and MODEL.

1. `CMD ask SPLIT W SEED` prints all items. Each is a question of the user and what your long-term memory returned for it. Items have nothing to do with each other.
2. Answer the user for each item in one or two sentences, as you would in a chat, with nothing but what memory returned for this item. Write the answers yourself, no program.
3. Save all of them in one call, each with its two-digit number, one line each. It must print `saved`:

   ```
   CMD save SPLIT W SEED MODEL <<'END_7F3A'
   00 <answer>
   01 <answer>
   END_7F3A
   ```

Do not open any file or use another tool. Your whole final report is the single word DONE.
