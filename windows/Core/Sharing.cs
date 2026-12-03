using uniffi.plaintext_ffi;

namespace Plaintext;

/// <summary>Sharing's state: each account's Inbox (items people sent, agents' access requests), read after every sync.</summary>
internal sealed partial class Model
{
    readonly Dictionary<string, InboxEntry[]> inbox = [];
    /// <summary>Inbox entries saved or dismissed here: gone from the server, so a sync that started before can't bring them back.</summary>
    readonly HashSet<string> droppedInbox = [];

    /// <summary>An unlocked account's Inbox, newest first, as the last sync found it.</summary>
    public InboxEntry[] Inbox(string account) => inbox.GetValueOrDefault(account) ?? [];

    /// <summary>The Inbox's badge: what can be acted on (an unreadable entry has no id), over the unlocked accounts.</summary>
    public int InboxCount => Accounts.Sum(a => Inbox(a.Id).Count(x => x.Id.Length > 0));

    /// <summary>Saved or dismissed: off the Inbox now, not after the next sync.</summary>
    public void DropInbox(string account, string id)
    {
        droppedInbox.Add(id);
        inbox[account] = [.. Inbox(account).Where(x => x.Id != id)];
        Notify();
    }

    /// <summary>Vaults an account can share, or give an agent: ones it manages, never the one made at signup (it holds the account's own login).</summary>
    public VaultInfo[] Shareable(string account) => [.. Vaults.Where(v => v.AccountId == account && v.Role == Role.Owner && !v.IsDefault)];

    /// <summary>Vaults an account can add items to (an Inbox item saved there, say).</summary>
    public VaultInfo[] Writable(string account) => [.. Vaults.Where(v => v.AccountId == account && v.Role is Role r && r != Role.Reader)];

    /// <summary>
    /// Only the account's own agents, verified, ask for access: the server alone could claim an agent is yours, and a
    /// request from anyone else is a lure.
    /// </summary>
    public static bool FromMyAgent(InboxEntry e) => e.FromAgentOfMine && e.Verified;

    /// <summary>Expiry choices for a vault role or a sent item, in seconds from now (0 = never).</summary>
    public static readonly (long Seconds, string Name)[] Expiries = [(0, "Never"), (86_400, "In a day"), (604_800, "In a week"), (2_592_000, "In 30 days")];

    /// <summary>A share link's choices: it always expires, after 30 days at most.</summary>
    public static readonly (long Seconds, string Name)[] LinkExpiries = [(3_600, "In an hour"), (86_400, "In a day"), (604_800, "In a week"), (2_592_000, "In 30 days")];

    /// <summary>Unix seconds <paramref name="seconds"/> from now, or null for never.</summary>
    public static ulong? ExpiresAt(long seconds) => seconds == 0 ? null : (ulong)(DateTimeOffset.UtcNow.ToUnixTimeSeconds() + seconds);
}

internal static partial class Text
{
    /// <summary>A vault role as the apps word it; null is a role that expired.</summary>
    public static string RoleName(Role? r) => r switch
    {
        Role.Owner => "Can manage",
        Role.Writer => "Can edit",
        Role.Reader => "Can view",
        _ => "Access ended",
    };

    /// <summary>A vault's name, or "Untitled vault".</summary>
    public static string VaultName(VaultInfo v) => v.Name.Length == 0 ? "Untitled vault" : v.Name;

    /// <summary>A Unix time in seconds, with its time of day (an agent's last activity, an audit entry).</summary>
    public static string When(ulong seconds) => Date(seconds * 1000);
}
