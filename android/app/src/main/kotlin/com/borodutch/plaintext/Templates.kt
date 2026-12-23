package com.borodutch.plaintext

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material.icons.rounded.ExpandMore
import androidx.compose.material.icons.rounded.RemoveCircleOutline
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.Role as SemanticsRole
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import uniffi.plaintext_ffi.FieldData
import uniffi.plaintext_ffi.Role
import uniffi.plaintext_ffi.SectionData
import uniffi.plaintext_ffi.TemplateData
import uniffi.plaintext_ffi.VaultInfo
import uniffi.plaintext_ffi.templateIcons

/** An item template someone made, with the vault it's in (DESIGN "Item templates"). */
data class OwnTemplate(val vault: VaultInfo, val t: TemplateData) {
    val canEdit get() = vault.role != null && vault.role != Role.READER

    companion object {
        /** Every vault's templates by name, one in a vault two accounts here share only once. */
        fun all(vaults: List<VaultInfo>): List<OwnTemplate> =
            vaults.flatMap { v -> v.templates.map { OwnTemplate(v, it) } }.sortedByDescending { it.canEdit }.distinctBy { it.vault.id to it.t.id }.sortedBy { it.t.name.lowercase() }
    }
}

/** *New template*, *Edit template* and *Save as template*: its name, icon, vault, and its fields with their types. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun TemplateEditor(r: Route.Template) {
    val model = LocalContext.current.model
    var d by r::draft
    var place by r::place
    var busy by r::busy
    var error by r::error
    var confirmDiscard by remember { mutableStateOf(false) }
    var sectionName by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(d) { model.touch() }

    fun back() { if (busy) return; if (d != r.data) confirmDiscard = true else model.pop() }
    // Kept on this phone first, which is quick, then sent once the screen is gone (DESIGN "Saving an item").
    fun save() {
        if (busy) return
        busy = true
        error = null
        val (a, v) = place
        val t = d
        val e = model.epoch
        model.act {
            try {
                model.call { it.saveTemplate(a, v, t) }
            } catch (x: Exception) {
                if (model.epoch == e) error = errorText(x)
                return@act
            } finally { busy = false }
            if (model.epoch != e) return@act
            model.reload()
            model.stack.remove(r)
            model.flash(t("Saved"))
            model.pushTemplates(a, v)
        }
    }
    BackHandler { back() }

    Screen(
        if (r.fresh) t("New template") else t("Edit template"), onBack = ::back, close = true,
        actions = {
            TextButton(onClick = ::save, enabled = !busy && d.name.isNotBlank()) { if (busy) CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp) else Text(t("Save")) }
        },
    ) { m ->
        Column(m.imePadding().verticalScroll(rememberScrollState()).padding(16.dp), verticalArrangement = Arrangement.spacedBy(14.dp)) {
            ErrorNote(error)
            Field(t("Name"), d.name, { d = d.copy(name = it.upTo(60)) })
            if (d.kind.isNotEmpty()) Text(t("Items made from it are of the kind {kind}.", "kind" to kindName(d.kind)), color = P.muted, style = MaterialTheme.typography.bodySmall)
            if (r.fresh) {
                val writable = model.vaults.filter { it.role != null && it.role != Role.READER }
                val name = { v: VaultInfo -> if (model.accounts.size > 1) "${vaultName(v.name)} (${model.account(v.accountId)?.username.orEmpty()})" else vaultName(v.name) }
                Pick(t("Vault"), writable.firstOrNull { it.accountId to it.id == place }?.let(name).orEmpty(), writable.map { v -> name(v) to { place = v.accountId to v.id } })
                Text(t("Everyone in this vault can use it."), color = P.muted, style = MaterialTheme.typography.bodySmall)
            } else Text(t("Items already made from it don’t change."), color = P.muted, style = MaterialTheme.typography.bodySmall)
            Text(t("Icon"), color = P.muted, style = MaterialTheme.typography.labelLarge)
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                (listOf("" to t("The kind’s own icon")) + templateIcons().map { it.id to t(it.name) }).forEach { (id, name) ->
                    val on = d.icon == id
                    Box(
                        Modifier.size(48.dp).clip(RoundedCornerShape(10.dp)).background(if (on) P.accent else P.surface)
                            .selectable(on, role = SemanticsRole.RadioButton) { d = d.copy(icon = id) }.semantics { contentDescription = name },
                        contentAlignment = Alignment.Center,
                    ) { Icon(kindIcon(d.kind, id), null, tint = if (on) P.accentFg else P.accent) }
                }
            }
            if (d.kind == "login" || d.kind == "password") Text(t("The username, password, websites and one-time code are always there."), color = P.muted, style = MaterialTheme.typography.bodySmall)
            d.sections.forEachIndexed { si, s ->
                fun set(fields: List<FieldData>) { d = d.copy(sections = if (fields.isEmpty()) d.sections.filterIndexed { j, _ -> j != si } else d.sections.mapIndexed { j, x -> if (j == si) x.copy(fields = fields) else x }) }
                Field(t("Section name"), s.title, { name -> d = d.copy(sections = d.sections.mapIndexed { j, x -> if (j == si) x.copy(title = name.upTo(100)) else x }) })
                s.fields.forEachIndexed { fi, f ->
                    fun put(n: FieldData) = set(s.fields.mapIndexed { j, x -> if (j == fi) n else x })
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        Field(t("Label"), f.label, { put(f.copy(label = it.upTo(100))) }, Modifier.weight(1f))
                        Pick(t("Type"), fieldKinds.firstOrNull { it.first == f.kind }?.third ?: f.kind.replace('_', ' '), fieldKinds.map { (k, _, name) -> name to { put(f.copy(kind = k)) } })
                        IconButton(onClick = { set(s.fields.filterIndexed { j, _ -> j != fi }) }) { Icon(Icons.Rounded.RemoveCircleOutline, t("Remove field"), tint = P.muted) }
                    }
                }
            }
            AddField { kind, label ->
                val f = FieldData(label, kind, "", "")
                d = d.copy(sections = if (d.sections.isEmpty()) listOf(SectionData("", listOf(f))) else d.sections.dropLast(1) + d.sections.last().let { it.copy(fields = it.fields + f) })
            }
            TextButton(onClick = { sectionName = "" }) { Icon(Icons.Rounded.Add, null); Spacer(Modifier.size(6.dp)); Text(t("Add section")) }
            Spacer(Modifier.size(48.dp))
        }
    }
    sectionName?.let { name ->
        SectionNameDialog(name, { sectionName = it }) {
            d = d.copy(sections = d.sections + it)
            sectionName = null
        }
    }
    if (confirmDiscard) AlertDialog(
        onDismissRequest = { confirmDiscard = false },
        title = { Text(t("Discard your changes?")) },
        confirmButton = { TextButton(onClick = { confirmDiscard = false; model.pop() }) { Text(t("Discard changes"), color = P.danger) } },
        dismissButton = { TextButton(onClick = { confirmDiscard = false }) { Text(t("Keep editing")) } },
    )
}

/** At most [n] characters, counted as the core does, so an emoji isn't cut in half. */
private fun String.upTo(n: Int) = if (codePointCount(0, length) > n) substring(0, offsetByCodePoints(0, n)) else this

/** A button that says what's picked and opens the choices. */
@Composable
private fun Pick(label: String, now: String, choices: List<Pair<String, () -> Unit>>) {
    var open by remember { mutableStateOf(false) }
    Box {
        TextButton(onClick = { open = true }, modifier = Modifier.semantics { contentDescription = "$label: $now" }) { Text(now); Icon(Icons.Rounded.ExpandMore, null) }
        DropdownMenu(open, { open = false }) { choices.forEach { (name, pick) -> DropdownMenuItem({ Text(name) }, { open = false; pick() }) } }
    }
}
