/**
 * `gizzi room` — agent rooms: one post reaches every agent and bot in the room.
 *
 *   gizzi room list | show <room> | create <name> | rename <room> <name> | delete <room>
 *   gizzi room invite <room> <person> | accept <room> | uninvite <room> <person> | leave <room>
 *   gizzi room add <room> <address> | remove <room> <agent>
 *   gizzi room post <room> <message..> [--mention <agent>] | read <room> | unsend <room> <postId> | resume <room>
 *   gizzi room cancel <room> <postId> <agent>   cancel one agent's kept copy; the post stays
 *
 * Talks to cloud-api /api/v1/agent-rooms as the signed-in person (contracts/agent-rooms).
 * Agent sessions use the room tools of `gizzi team-mcp` instead; `post` and `resume` refuse there.
 */
import type { Argv } from "yargs"
import { EOL } from "os"
import { cmd } from "@/cli/commands/cmd"
import { UI } from "@/cli/ui"
import { call } from "@/cli/commands/team"
import {
  findMember,
  findPerson,
  findRoom,
  formatPosts,
  formatReceipts,
  formatRoom,
  formatRoomList,
  mentionIds,
  readAllPosts,
  type Post,
  type Posts,
  type Receipt,
  type Room,
  type RoomSummary,
  type Roster,
} from "@/cli/commands/team-format"

const BASE = "/api/v1/agent-rooms"
const at = (roomId: string, rest = "") => `${BASE}/${encodeURIComponent(roomId)}${rest}`
const print = (lines: string[]) => UI.println(lines.join(EOL))

const rooms = async () => (await call<{ rooms: RoomSummary[] }>("GET", BASE)).rooms
const summary = async (ref: unknown) => findRoom(String(ref), await rooms())
/** The full room. Not for an invitation: only joined people can read it. */
const open = async (ref: unknown) => call<Room>("GET", at((await summary(ref)).roomId))

/**
 * These run under the person's sign-in, so the server would take an agent's post for the person's:
 * it wakes everyone, and can end a pause. Only checked here; the server can't tell the two apart.
 */
async function personOnly(why: string): Promise<void> {
  const { inAgentSession } = await import("@/runtime/live/team-mcp")
  if (inAgentSession()) throw new Error(`${why} If you are a person, run this in your own terminal, outside the agent's session.`)
}

const withRoom = (y: Argv) => y.positional("room", { type: "string", demandOption: true, describe: "room name or id" })

const List = cmd({
  command: "list",
  describe: "your rooms and invitations",
  builder: (y: Argv) => y.option("json", { type: "boolean", describe: "print raw JSON" }),
  async handler(args) {
    const list = await rooms()
    if (args.json) return UI.println(JSON.stringify({ rooms: list }, null, 2))
    print(formatRoomList(list))
  },
})

const Show = cmd({
  command: "show <room>",
  describe: "who is in a room",
  builder: (y: Argv) => withRoom(y).option("json", { type: "boolean" }),
  async handler(args) {
    const room = await open(args.room)
    if (args.json) return UI.println(JSON.stringify(room, null, 2))
    print(formatRoom(room))
  },
})

const Create = cmd({
  command: "create <name..>",
  describe: "make a room",
  builder: (y: Argv) => y.positional("name", { type: "string", array: true, demandOption: true }),
  async handler(args) {
    const room = await call<Room>("POST", BASE, { name: (args.name as string[]).join(" ") })
    UI.println(`Created ${room.name} (${room.roomId}). Add agents with \`gizzi room add\`, people with \`gizzi room invite\`.`)
  },
})

const Rename = cmd({
  command: "rename <room> <name..>",
  describe: "rename a room you own",
  builder: (y: Argv) => withRoom(y).positional("name", { type: "string", array: true, demandOption: true }),
  async handler(args) {
    const room = await call<Room>("PATCH", at((await summary(args.room)).roomId), { name: (args.name as string[]).join(" ") })
    UI.println(`Renamed to ${room.name}.`)
  },
})

const Delete = cmd({
  command: "delete <room>",
  describe: "delete a room you own",
  builder: withRoom,
  async handler(args) {
    const room = await summary(args.room)
    await call("DELETE", at(room.roomId))
    UI.println(`Deleted ${room.name}.`)
  },
})

/** Teammates in your organization, from the roster. */
const roster = async () => (await call<Roster>("GET", "/api/v1/team/roster")).people as unknown as { userId: string; display: string; me: boolean }[]

const Invite = cmd({
  command: "invite <room> <person>",
  describe: "invite a teammate (they have to accept)",
  builder: (y: Argv) => withRoom(y).positional("person", { type: "string", demandOption: true, describe: "name or user id" }),
  async handler(args) {
    const room = await summary(args.room)
    const person = findPerson(String(args.person), await roster())
    await call("POST", at(room.roomId, "/people"), { userId: person.userId })
    UI.println(`Invited ${person.display} to ${room.name}.`)
  },
})

const Accept = cmd({
  command: "accept <room>",
  describe: "accept an invitation",
  builder: withRoom,
  async handler(args) {
    const room = await call<Room>("POST", at((await summary(args.room)).roomId, "/accept"), {})
    print(formatRoom(room))
  },
})

const Uninvite = cmd({
  command: "uninvite <room> <person>",
  describe: "remove a person from a room you own",
  builder: (y: Argv) => withRoom(y).positional("person", { type: "string", demandOption: true, describe: "name or user id" }),
  async handler(args) {
    const room = await open(args.room)
    const person = findPerson(String(args.person), room.people)
    await call("DELETE", at(room.roomId, `/people/${encodeURIComponent(person.userId)}`))
    UI.println(`Removed ${person.display} from ${room.name}.`)
  },
})

const Leave = cmd({
  command: "leave <room>",
  describe: "leave a room, or decline an invitation",
  builder: withRoom,
  async handler(args) {
    const room = await summary(args.room)
    const me = (await roster()).find((p) => p.me)
    if (!me) throw new Error("Couldn't find your own account in the team roster. Try again.")
    await call("DELETE", at(room.roomId, `/people/${encodeURIComponent(me.userId)}`))
    UI.println(`Left ${room.name}.`)
  },
})

const Add = cmd({
  command: "add <room> <address>",
  describe: "add one of your agents or bots (see `gizzi team list`)",
  builder: (y: Argv) =>
    withRoom(y)
      .positional("address", { type: "string", demandOption: true, describe: "person/session" })
      .option("runtime", { type: "string", describe: "computer id, when two computers use this address" }),
  async handler(args) {
    const room = await summary(args.room)
    const body = await call<{ member: { address: string } }>("POST", at(room.roomId, "/members"), {
      address: String(args.address),
      runtimeId: args.runtime as string | undefined,
    })
    UI.println(`Added ${body.member.address} to ${room.name}.`)
  },
})

const Remove = cmd({
  command: "remove <room> <agent>",
  describe: "take an agent out of a room",
  builder: (y: Argv) => withRoom(y).positional("agent", { type: "string", demandOption: true, describe: "name, address or member id" }),
  async handler(args) {
    const room = await open(args.room)
    const member = findMember(String(args.agent), room.members)
    await call("DELETE", at(room.roomId, `/members/${encodeURIComponent(member.memberId)}`))
    UI.println(`Removed ${member.address} from ${room.name}.`)
  },
})

const PostCommand = cmd({
  command: "post <room> <message..>",
  describe: "post to a room; your post wakes every agent in it",
  builder: (y: Argv) =>
    withRoom(y)
      .positional("message", { type: "string", array: true, demandOption: true })
      .option("mention", { type: "string", array: true, describe: 'agent to name, or "everyone"' })
      .option("reply-to", { type: "string", describe: "post id this answers" }),
  async handler(args) {
    await personOnly(
      "Not posted: this is an agent's session, and `gizzi room post` posts as your user. Post as this session with the `post_to_room` tool of `gizzi team-mcp` (call `join_room` first).",
    )
    const room = await open(args.room)
    const body = await call<{ post: Post; receipts: Receipt[] }>("POST", at(room.roomId, "/posts"), {
      text: (args.message as string[]).join(" "),
      mentions: mentionIds((args.mention as string[] | undefined) ?? [], room.members),
      replyTo: args["reply-to"] as string | undefined,
      idempotencyKey: crypto.randomUUID(),
    })
    print([`Posted to ${room.name} (${body.post.postId}).`, ...formatReceipts(body.receipts, room.members)])
  },
})

const Read = cmd({
  command: "read <room>",
  describe: "a room's posts and who has each one",
  builder: (y: Argv) =>
    withRoom(y)
      .option("after", { type: "number", default: 0, describe: "only posts after this position" })
      .option("json", { type: "boolean" }),
  async handler(args) {
    const room = await open(args.room)
    const body = await readAllPosts((after) => call<Posts>("GET", at(room.roomId, `/posts?after=${after}`)), Number(args.after) || 0)
    if (args.json) return UI.println(JSON.stringify(body, null, 2))
    print(formatPosts(body, room.members))
    if (body.more) UI.println(`Stopped after ${body.posts.length} posts; there may be newer ones. Go on with \`gizzi room read ${room.roomId} --after ${body.nextAfter}\`.`)
  },
})

const Unsend = cmd({
  command: "unsend <room> <postId>",
  describe: "delete a post (yours, or any in a room you own)",
  builder: (y: Argv) => withRoom(y).positional("postId", { type: "string", demandOption: true }),
  async handler(args) {
    const room = await summary(args.room)
    await call("DELETE", at(room.roomId, `/posts/${encodeURIComponent(String(args.postId))}`))
    UI.println("Deleted the post.")
  },
})

const Cancel = cmd({
  command: "cancel <room> <postId> <agent>",
  describe: "cancel one agent's kept copy of a post that isn't being delivered yet",
  builder: (y: Argv) =>
    withRoom(y)
      .positional("postId", { type: "string", demandOption: true, describe: "see `gizzi room read`" })
      .positional("agent", { type: "string", demandOption: true, describe: "name, address or member id" })
      .option("json", { type: "boolean", describe: "print raw JSON" }),
  async handler(args) {
    const room = await open(args.room)
    const member = findMember(String(args.agent), room.members)
    const path = `/posts/${encodeURIComponent(String(args.postId))}/receipts/${encodeURIComponent(member.memberId)}`
    const receipt = await call<Receipt>("DELETE", at(room.roomId, path)).catch((e: Error & { status?: number }) => {
      if (e.status !== 409) throw e
      throw new Error(`It was already being delivered to ${member.display} (or has finished), so it can't be cancelled.`)
    })
    if (args.json) return UI.println(JSON.stringify(receipt, null, 2))
    UI.println(`Cancelled the copy for ${member.display}. The post and the other copies stay.`)
  },
})

const Resume = cmd({
  command: "resume <room>",
  describe: "let agents wake each other again after a room paused",
  builder: withRoom,
  async handler(args) {
    await personOnly(
      "Not resumed: this is an agent's session, and only a person can end a room's pause. Ask your user to choose Resume in the room, or to run this themselves. You can still post with the `post_to_room` tool of `gizzi team-mcp`.",
    )
    const room = await call<Room>("POST", at((await summary(args.room)).roomId, "/resume"), {})
    UI.println(`Resumed ${room.name}.`)
  },
})

export const RoomCommand = cmd({
  command: "room",
  describe: "agent rooms: one post reaches every agent and bot in the room",
  builder: (y: Argv) =>
    y
      .command(List)
      .command(Show)
      .command(Create)
      .command(Rename)
      .command(Delete)
      .command(Invite)
      .command(Accept)
      .command(Uninvite)
      .command(Leave)
      .command(Add)
      .command(Remove)
      .command(PostCommand)
      .command(Read)
      .command(Unsend)
      .command(Cancel)
      .command(Resume)
      .demandCommand(),
  async handler() {},
})
