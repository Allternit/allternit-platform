import { FREEWEIGHTS_ORIGIN, freeweightsKey, parseRepoId } from "./freeweightsUpload"

export const communityActions = ["overview", "following", "followers", "members", "likes", "likers", "follow", "unfollow", "like", "unlike"]

type Options = {
  org?: boolean
  dataset?: boolean
  offset?: number
  key?: () => string | undefined
  request?: (url: string, init: RequestInit) => Promise<Response>
}

export async function freeweightsCommunity(action: string, target: string, options: Options = {}) {
  if (!communityActions.includes(action)) throw new Error("Unknown community action")
  const method = ["follow", "like"].includes(action) ? "POST"
    : ["unfollow", "unlike"].includes(action) ? "DELETE" : "GET"
  let path: string
  let body: string | undefined
  if (["like", "unlike", "likers"].includes(action)) {
    if (options.org) throw new Error("Use owner/repository for likes")
    const { namespace, name } = parseRepoId(target)
    if (name.startsWith(".")) throw new Error("Invalid repository name")
    path = `/api/${options.dataset ? "datasets" : "models"}/${namespace}/${name}/${action === "likers" ? "likers" : "like"}`
  } else {
    if (options.dataset || !/^[a-zA-Z0-9][a-zA-Z0-9._-]{1,41}$/.test(target)) throw new Error("Expected a profile handle")
    if (method !== "GET") {
      path = "/api/fw/v1/follows"
      body = JSON.stringify({ target: { type: options.org ? "org" : "user", name: target } })
    } else {
      if (options.org && ["following", "likes"].includes(action)) throw new Error("Choose a user profile")
      path = `/api/${options.org || action === "members" ? "organizations" : "users"}/${target}/${action}`
    }
  }
  if (options.offset !== undefined) {
    if (method !== "GET" || action === "overview" || !Number.isSafeInteger(options.offset) || options.offset < 0) {
      throw new Error("Use a nonnegative integer offset for lists")
    }
    path += "?offset=" + options.offset
  }
  const headers = new Headers({ Accept: "application/json" })
  if (method !== "GET") {
    const key = (options.key ?? freeweightsKey)()
    if (!key) throw new Error("Set FREEWEIGHTS_TOKEN to an Allternit key with freeweights.write access")
    headers.set("Authorization", "Bearer " + key)
    if (body) headers.set("Content-Type", "application/json")
  }
  const response = await (options.request ?? fetch)(FREEWEIGHTS_ORIGIN + path, {
    method, headers, body, redirect: "error", signal: AbortSignal.timeout(15000),
  })
  if (!response.ok) {
    const hint = response.status === 403 ? "Check profile status and account-wide scope."
      : response.status === 404 ? "Check the target and server support." : "Check the service and retry."
    throw new Error(`Freeweights returned HTTP ${response.status}. ${hint}`)
  }
  return response.json()
}
