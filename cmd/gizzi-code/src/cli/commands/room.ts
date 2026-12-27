/**
 * `gizzi room` — agent rooms: one post reaches every agent and bot in the room.
 *
 *   gizzi room list | show <room> | read <room> | leave <room>
 *   gizzi room add <room> <address> | remove <room> <agent>
 *   gizzi room post | invite | resume | create | rename | delete | accept | uninvite | unsend | cancel
 *                                    only the person can: these open the Allternit app
 *
 * Talks to cloud-api /api/v1/agent-rooms with this terminal's token (contracts/agent-rooms). An agent
 * with a shell can read that token, so the cloud never takes it for the person (403 `person_required`),
 * and these commands store no person's session. Agents post with `gizzi team-mcp`.
 */
import type { Argv } from "yargs"
import { EOL } from "os"
import openUrl from "open"
import { cmd } from "@/cli/commands/cmd"
import { UI } from "@/cli/ui"
import { call } from "@/cli/commands/team"
import { ALLTERNIT_WORKSPACE_URL } from "@/constants/allternit-auth"
import {
  findMember,
  findRoom,
  formatPosts,
  formatRoom,
  formatRoomList,
  readAllPosts,
  type Posts,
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

/** Group chats, where rooms are listed. The app has no link to one room. */
const ROOMS_URL = `${ALLTERNIT_WORKSPACE_URL}/?view=groups-list`

/** A command only the person can do: sends nothing, says why, and opens the rooms in the app. */
const inTheApp = (command: string, describe: string, undone: string, next: string) =>
  cmd({
    command,
    describe: `${describe} (opens the Allternit app)`,
    // Options these took before still parse, so an old command line gets the answer below.
    builder: (y: Argv) => y.strict(false),
    async handler() {
      const { inAgentSession } = await import("@/runtime/live/team-mcp")
      print([
        `${undone} Only you can do this, signed in to the Allternit app: an agent on this computer could use this terminal's sign-in to act as you.`,
        next,
        ROOMS_URL,
      ])
      process.exitCode = 1
      if (!process.stdout.isTTY || inAgentSession()) return
      try {
        // Without a browser the child fails later, as an event.
        ;(await openUrl(ROOMS_URL)).on("error", () => {})
      } catch {
        // The link is already printed.
      }
    },
  })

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

const Create = inTheApp("create <name..>", "make a room", "No room was made.", "Choose New group chat in the app:")

const Rename = inTheApp("rename <room> <name..>", "rename a room you own", "Not renamed.", "Open the room in the app:")

const Delete = inTheApp("delete <room>", "delete a room you own", "Not deleted.", "Open the room in the app:")

const Invite = inTheApp("invite <room> <person>", "invite a teammate", "Not invited.", "Open the room in the app and add them there:")

const Accept = inTheApp("accept <room>", "accept an invitation", "Not accepted.", "Accept the invitation in the app:")

const Uninvite = inTheApp("uninvite <room> <person>", "remove a person from a room you own", "Not removed.", "Open the room in the app:")

const Leave = cmd({
  command: "leave <room>",
  describe: "leave a room, or decline an invitation",
  builder: withRoom,
  async handler(args) {
    const room = await summary(args.room)
    const roster = await call<Roster>("GET", "/api/v1/team/roster")
    const me = (roster.people as unknown as { userId: string; me: boolean }[]).find((p) => p.me)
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

const PostCommand = inTheApp(
  "post <room> <message..>",
  "post to a room as yourself",
  "Not posted.",
  "An agent posts as itself with the `post_to_room` tool of `gizzi team-mcp` (`join_room` first). To post as yourself, open the room in the app:",
)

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

const Unsend = inTheApp("unsend <room> <postId>", "delete a post", "Not deleted.", "Open the room in the app:")

const Cancel = inTheApp(
  "cancel <room> <postId> <agent>",
  "cancel one agent's kept copy of a post",
  "Not cancelled.",
  "Open that agent's receipt under the post in the app and choose Cancel this copy:",
)

const Resume = inTheApp(
  "resume <room>",
  "let agents wake each other again after a room paused",
  "Not resumed.",
  "Open the room in the app and choose Resume:",
)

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
