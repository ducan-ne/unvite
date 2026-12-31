"use server";

export async function greet(name: string) {
  await new Promise((resolve) => setTimeout(resolve, 50));
  return `Hello ${name}, from the server`;
}
