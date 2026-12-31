/** The end of a name that stays readable when its middle gives way: the extension and a few characters before it. */
export function splitName(name: string) {
  const characters = Array.from(name);
  const dot = characters.lastIndexOf(".");
  const extension = dot > 0 ? characters.length - dot : 0;
  const tail = (extension <= 10 ? extension : 0) + 4;
  if (characters.length <= tail * 2) return { stem: "", tail: name };
  return { stem: characters.slice(0, -tail).join(""), tail: characters.slice(-tail).join("") };
}
