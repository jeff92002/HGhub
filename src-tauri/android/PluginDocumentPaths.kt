package com.hghub.player

import java.net.URI
import java.net.URISyntaxException

internal object PluginDocumentPaths {
    fun resolve(base: List<String>, reference: String): List<String> {
        require(reference.isNotEmpty() && reference.none { it < ' ' || it == '\u007f' }) { "列表條目路徑無效" }
        val uri = try { URI(reference.replace(" ", "%20")) }
            catch (error: URISyntaxException) { throw IllegalArgumentException("列表條目路徑無效", error) }
        require(!uri.isAbsolute && uri.rawAuthority == null && uri.rawQuery == null && uri.rawFragment == null) { "目錄列表條目必須為相對檔案路徑" }
        require(!uri.rawPath.startsWith('/') && !Regex("(?i)%2f|%5c").containsMatchIn(uri.rawPath)) { "列表條目不能使用絕對路徑或編碼分隔符" }
        val path = uri.path
        require(path.none { it == '\\' || it < ' ' || it == '\u007f' }) { "列表條目路徑含非法字符" }
        val result = base.dropLast(1).toMutableList()
        for (segment in path.split('/')) {
            when (segment) {
                "", "." -> Unit
                ".." -> {
                    require(result.isNotEmpty()) { "列表條目越出了獲授權目錄" }
                    result.removeAt(result.lastIndex)
                }
                else -> result.add(segment)
            }
        }
        require(result.isNotEmpty()) { "列表條目必須指向檔案" }
        return result
    }
}
