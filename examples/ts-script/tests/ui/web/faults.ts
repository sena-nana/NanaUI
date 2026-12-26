export function thrown(what: string): never {
  // A comment, 中文 and a type: none of them is in the bundle.
  const 错误: Error = new Error(what);
  throw 错误;
}
